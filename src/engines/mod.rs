pub mod vi_telex;
pub mod zh_pinyin;

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::config::DaemonConfig;
use crate::engines::vi_telex::TelexEngine;
use crate::engines::zh_pinyin::ZhPinyinEngine;

pub const ENGINE_VI_TELEX: &str = "vi-telex";
pub use zh_pinyin::ENGINE_ZH_PINYIN;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextDiff {
    pub backspaces: usize,
    pub text: String,
}

impl TextDiff {
    pub fn empty() -> Self {
        Self {
            backspaces: 0,
            text: String::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.backspaces == 0 && self.text.is_empty()
    }
}

pub fn compute_minimal_diff(old: &str, new: &str) -> TextDiff {
    if old == new {
        return TextDiff::empty();
    }
    let mut old_chars = old.chars();
    let mut new_chars = new.chars();
    let mut common_bytes_new = 0usize;

    loop {
        let old_before = old_chars.as_str();
        let new_before = new_chars.as_str();
        match (old_chars.next(), new_chars.next()) {
            (Some(o), Some(n)) if o == n => {
                common_bytes_new += n.len_utf8();
            }
            (Some(_), _) => {
                return TextDiff {
                    backspaces: old_before.chars().count(),
                    text: new_before.to_string(),
                };
            }
            (None, _) => {
                return TextDiff {
                    backspaces: 0,
                    text: new[common_bytes_new..].to_string(),
                };
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryKind {
    StaticXkb,
    UnicodeCommit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineDescriptor {
    pub id: &'static str,
    pub short_badge: &'static str,
    pub display_name: &'static str,
    pub delivery: DeliveryKind,
    pub uses_candidates: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateState {
    pub engine_id: String,
    pub preedit: String,
    pub candidates: Vec<String>,
    pub selected: usize,
    pub page: usize,
    pub total_pages: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineKey {
    Char(char),
    Backspace,
    Space,
    Enter { shift: bool },
    Tab { shift: bool },
    Escape,
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineTapKey {
    Enter,
    Tab,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineAction {
    PassThrough,
    Swallow,
    EmitDiff(TextDiff),
    CommitUnicode(String),
    EmitDiffAndKeyTap {
        diff: TextDiff,
        key: EngineTapKey,
        shift: bool,
    },
}

pub trait InputEngine: Send {
    fn descriptor(&self) -> EngineDescriptor;
    fn handle_key(&mut self, key: EngineKey) -> EngineAction;
    fn flush(&mut self);
    fn is_composing(&self) -> bool;

    fn has_flushable_state(&self) -> bool {
        self.is_composing()
    }

    fn candidate_state(&self) -> Option<CandidateState> {
        None
    }

    fn select_candidate(&mut self, _index: usize) -> Option<EngineAction> {
        None
    }

    fn restore_raw_word(&mut self) -> Option<EngineAction> {
        None
    }

    fn deactivate(&mut self) -> EngineAction {
        self.flush();
        EngineAction::Swallow
    }

    fn reload_settings(&mut self, _config: &DaemonConfig) {}
}

struct RegisteredEngine {
    descriptor: EngineDescriptor,
    build: fn(&DaemonConfig) -> Box<dyn InputEngine>,
}

fn build_vi_telex(config: &DaemonConfig) -> Box<dyn InputEngine> {
    Box::new(TelexEngine::with_options(
        config.macro_table(),
        config.restore_double_tone_undo,
    ))
}

fn build_zh_pinyin(_config: &DaemonConfig) -> Box<dyn InputEngine> {
    Box::new(ZhPinyinEngine::new())
}

const REGISTERED_ENGINES: [RegisteredEngine; 2] = [
    RegisteredEngine {
        descriptor: vi_telex::DESCRIPTOR,
        build: build_vi_telex,
    },
    RegisteredEngine {
        descriptor: zh_pinyin::DESCRIPTOR,
        build: build_zh_pinyin,
    },
];

const KNOWN_DESCRIPTORS: [EngineDescriptor; REGISTERED_ENGINES.len()] = {
    let mut descriptors = [REGISTERED_ENGINES[0].descriptor; REGISTERED_ENGINES.len()];
    let mut i = 0;
    while i < REGISTERED_ENGINES.len() {
        descriptors[i] = REGISTERED_ENGINES[i].descriptor;
        i += 1;
    }
    descriptors
};

const KNOWN_IDS: [&str; REGISTERED_ENGINES.len()] = {
    let mut ids = [REGISTERED_ENGINES[0].descriptor.id; REGISTERED_ENGINES.len()];
    let mut i = 0;
    while i < REGISTERED_ENGINES.len() {
        ids[i] = REGISTERED_ENGINES[i].descriptor.id;
        i += 1;
    }
    ids
};

pub struct EngineRegistry {
    instances: Vec<(&'static str, Box<dyn InputEngine>)>,
}

impl EngineRegistry {
    pub const fn known_descriptors() -> &'static [EngineDescriptor] {
        &KNOWN_DESCRIPTORS
    }

    pub const fn known_ids() -> &'static [&'static str] {
        &KNOWN_IDS
    }

    pub fn is_known_engine(id: &str) -> bool {
        Self::descriptor_for(id).is_some()
    }

    pub fn descriptor_for(id: &str) -> Option<EngineDescriptor> {
        REGISTERED_ENGINES
            .iter()
            .find(|entry| entry.descriptor.id == id)
            .map(|entry| entry.descriptor)
    }

    pub fn instantiate(id: &str, config: &DaemonConfig) -> Option<Box<dyn InputEngine>> {
        REGISTERED_ENGINES
            .iter()
            .find(|entry| entry.descriptor.id == id)
            .map(|entry| (entry.build)(config))
    }

    pub fn normalize_enabled_engines(raw: &[String]) -> Result<Vec<String>, String> {
        let mut normalized = Vec::with_capacity(raw.len());
        for entry in raw {
            let trimmed = entry.trim();
            if trimmed.is_empty() {
                return Err("enabled_engines must not contain empty engine ids".to_string());
            }
            let Some(descriptor) = Self::descriptor_for(trimmed) else {
                return Err(format!(
                    "unknown input engine '{trimmed}' (available: {})",
                    Self::known_ids().join(", ")
                ));
            };
            if !normalized.iter().any(|existing: &String| existing == descriptor.id) {
                normalized.push(descriptor.id.to_string());
            }
        }
        if normalized.is_empty() {
            return Err("enabled_engines must contain at least one engine".to_string());
        }
        Ok(normalized)
    }

    pub fn from_config(config: &DaemonConfig) -> Self {
        let mut registry = Self {
            instances: Vec::with_capacity(config.enabled_engines.len()),
        };
        registry.reload_settings(config);
        registry
    }

    pub fn get(&self, id: &str) -> Option<&dyn InputEngine> {
        self.instances
            .iter()
            .find(|(entry_id, _)| *entry_id == id)
            .map(|(_, engine)| engine.as_ref())
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut (dyn InputEngine + 'static)> {
        self.instances
            .iter_mut()
            .find(|(entry_id, _)| *entry_id == id)
            .map(|(_, engine)| engine.as_mut())
    }

    pub fn flush_all(&mut self) {
        for (_, engine) in &mut self.instances {
            engine.flush();
        }
    }

    pub fn is_any_composing(&self) -> bool {
        self.instances
            .iter()
            .any(|(_, engine)| engine.is_composing())
    }

    pub fn reload_settings(&mut self, cfg: &DaemonConfig) {
        self.instances.retain(|(entry_id, _)| {
            cfg.enabled_engines
                .iter()
                .any(|enabled| enabled == entry_id)
        });

        for id in &cfg.enabled_engines {
            if let Some((_, engine)) = self
                .instances
                .iter_mut()
                .find(|(entry_id, _)| *entry_id == id.as_str())
            {
                engine.reload_settings(cfg);
            } else if let Some(registered) = REGISTERED_ENGINES
                .iter()
                .find(|entry| entry.descriptor.id == id.as_str())
            {
                let engine = (registered.build)(cfg);
                self.instances.push((registered.descriptor.id, engine));
            }
        }
    }
}

impl Default for EngineRegistry {
    fn default() -> Self {
        Self::from_config(&DaemonConfig::default())
    }
}

impl fmt::Debug for EngineRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ids: Vec<&str> = self.instances.iter().map(|(id, _)| *id).collect();
        f.debug_struct("EngineRegistry")
            .field("loaded_engines", &ids)
            .finish()
    }
}

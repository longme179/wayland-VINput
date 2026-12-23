pub mod dict;
pub mod segmenter;

use std::collections::HashSet;

use crate::engines::{
    CandidateState, DeliveryKind, EngineAction, EngineDescriptor, EngineKey, InputEngine,
};

use self::dict::PinyinDict;
use self::segmenter::{SegmentToken, canonical_syllable, format_preedit, segment_pinyin};

pub const ENGINE_ZH_PINYIN: &str = "zh-pinyin";
pub const PAGE_SIZE: usize = 9;

const MAX_PREEDIT_LEN: usize = 64;
const MAX_CANDIDATES: usize = 90;
const PREFIX_PAGE1_SINGLES: usize = 5;
const PREFIX_PAGE1_ABBRS: usize = 4;

pub const DESCRIPTOR: EngineDescriptor = EngineDescriptor {
    id: ENGINE_ZH_PINYIN,
    short_badge: "ZH",
    display_name: "Chinese (Pinyin)",
    delivery: DeliveryKind::UnicodeCommit,
    uses_candidates: true,
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct CandidateItem {
    text: String,
    consume_len: usize,
}

fn push_unique(
    out: &mut Vec<CandidateItem>,
    seen: &mut HashSet<String>,
    text: &str,
    consume_len: usize,
) {
    if out.len() >= MAX_CANDIDATES || text.is_empty() {
        return;
    }
    if seen.insert(text.to_string()) {
        out.push(CandidateItem {
            text: text.to_string(),
            consume_len,
        });
    }
}

fn build_candidates(raw: &str, tokens: &[SegmentToken], dict: &PinyinDict) -> Vec<CandidateItem> {
    if raw.is_empty() || tokens.is_empty() {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let full_consume = raw.len();
    let has_apostrophe = raw.contains('\'');
    let all_complete = tokens.iter().all(|token| token.complete);
    let canonical_tokens: Vec<&str> = tokens
        .iter()
        .map(|token| canonical_syllable(&token.text))
        .collect();

    if all_complete {
        if has_apostrophe {
            if let Some(entry) = dict.lookup_syllables_key(&canonical_tokens) {
                for &cand in &entry.candidates {
                    push_unique(&mut out, &mut seen, cand, full_consume);
                }
            }
        } else {
            let canonical_joined: String = canonical_tokens.concat();
            for cand in dict.lookup_exact_joined(&canonical_joined) {
                push_unique(&mut out, &mut seen, cand, full_consume);
            }
        }

        if tokens.len() >= 2 {
            for composed in dict.compose_greedy_phrases(&canonical_tokens) {
                push_unique(&mut out, &mut seen, &composed, full_consume);
            }
        }
    } else if tokens.len() == 1 {
        let singles = dict.lookup_single_prefix(canonical_tokens[0], 45);
        let abbrs = if !has_apostrophe && (2..=4).contains(&raw.len()) {
            dict.lookup_abbreviation(raw, 27)
        } else {
            Vec::new()
        };
        if abbrs.is_empty() {
            for cand in singles {
                push_unique(&mut out, &mut seen, cand, full_consume);
            }
        } else {
            for cand in singles.iter().take(PREFIX_PAGE1_SINGLES) {
                push_unique(&mut out, &mut seen, cand, full_consume);
            }
            for cand in abbrs.iter().take(PREFIX_PAGE1_ABBRS) {
                push_unique(&mut out, &mut seen, cand, full_consume);
            }
            for cand in singles.iter().skip(PREFIX_PAGE1_SINGLES) {
                push_unique(&mut out, &mut seen, cand, full_consume);
            }
            for cand in abbrs.iter().skip(PREFIX_PAGE1_ABBRS) {
                push_unique(&mut out, &mut seen, cand, full_consume);
            }
        }
    } else {
        let prefix_len = tokens.len() - 1;
        if tokens[..prefix_len].iter().all(|token| token.complete) {
            let mut prefix_key = String::with_capacity(raw.len() + tokens.len());
            for (idx, syl) in canonical_tokens.iter().enumerate() {
                if idx > 0 {
                    prefix_key.push('\'');
                }
                prefix_key.push_str(syl);
            }
            for cand in dict.lookup_phrase_prefix(&prefix_key, tokens.len(), 18) {
                push_unique(&mut out, &mut seen, cand, full_consume);
            }
        }
        if !has_apostrophe && (2..=4).contains(&raw.len()) {
            for cand in dict.lookup_abbreviation(raw, 27) {
                push_unique(&mut out, &mut seen, cand, full_consume);
            }
        }
    }

    if tokens.len() >= 2 {
        let complete_prefix_len = tokens.iter().take_while(|token| token.complete).count();
        let max_phrase_k = complete_prefix_len.min(tokens.len() - 1).min(4);
        for k in (2..=max_phrase_k).rev() {
            if let Some(entry) = dict.lookup_syllables_key(&canonical_tokens[..k]) {
                let consume = tokens[k - 1].raw_end;
                for &cand in &entry.candidates {
                    push_unique(&mut out, &mut seen, cand, consume);
                }
            }
        }

        if tokens[0].complete
            && let Some(entry) = dict.lookup_syllables_key(&canonical_tokens[..1])
        {
            let consume = tokens[0].raw_end;
            for &cand in &entry.candidates {
                push_unique(&mut out, &mut seen, cand, consume);
            }
        }
    }

    if all_complete && !has_apostrophe && (2..=4).contains(&raw.len()) {
        for cand in dict.lookup_abbreviation(raw, 18) {
            push_unique(&mut out, &mut seen, cand, full_consume);
        }
    }

    out
}

#[derive(Debug, Default)]
pub struct ZhPinyinEngine {
    raw: String,
    display_preedit: String,
    candidates: Vec<CandidateItem>,
    page: usize,
    selected: usize,
    quote_open: bool,
}

impl ZhPinyinEngine {
    pub fn new() -> Self {
        Self::default()
    }

    fn total_pages(&self) -> usize {
        self.candidates.len().div_ceil(PAGE_SIZE)
    }

    fn current_page_slice(&self) -> &[CandidateItem] {
        let start = self.page.saturating_mul(PAGE_SIZE);
        if start >= self.candidates.len() {
            return &[];
        }
        let end = (start + PAGE_SIZE).min(self.candidates.len());
        &self.candidates[start..end]
    }

    fn refresh_candidates(&mut self) {
        let tokens = segment_pinyin(&self.raw);
        self.display_preedit = format_preedit(&self.raw, &tokens);
        self.candidates = build_candidates(&self.raw, &tokens, dict::get());
        self.page = 0;
        self.selected = 0;
    }

    fn prev_page(&mut self) {
        if self.page > 0 {
            self.page -= 1;
            self.selected = 0;
        }
    }

    fn next_page(&mut self) {
        if self.page + 1 < self.total_pages() {
            self.page += 1;
            self.selected = 0;
        }
    }

    fn move_selection_prev(&mut self) {
        if self.current_page_slice().is_empty() {
            return;
        }
        if self.selected > 0 {
            self.selected -= 1;
        } else if self.page > 0 {
            self.page -= 1;
            self.selected = self.current_page_slice().len().saturating_sub(1);
        }
    }

    fn move_selection_next(&mut self) {
        let page_len = self.current_page_slice().len();
        if page_len == 0 {
            return;
        }
        if self.selected + 1 < page_len {
            self.selected += 1;
        } else if self.page + 1 < self.total_pages() {
            self.page += 1;
            self.selected = 0;
        }
    }

    fn clear_composition(&mut self) {
        self.raw.clear();
        self.display_preedit.clear();
        self.candidates.clear();
        self.page = 0;
        self.selected = 0;
    }

    fn map_punctuation(&mut self, ch: char) -> Option<&'static str> {
        match ch {
            ',' => Some("，"),
            '.' => Some("。"),
            '?' => Some("？"),
            '!' => Some("！"),
            ';' => Some("；"),
            ':' => Some("："),
            '(' => Some("（"),
            ')' => Some("）"),
            '<' => Some("《"),
            '>' => Some("》"),
            '\\' => Some("、"),
            '"' => {
                let quote = if self.quote_open { "”" } else { "“" };
                self.quote_open = !self.quote_open;
                Some(quote)
            }
            _ => None,
        }
    }

    fn commit_selected_with_suffix(&mut self, suffix: &str) -> EngineAction {
        let mut text = if let Some(item) = self
            .page
            .checked_mul(PAGE_SIZE)
            .and_then(|start| start.checked_add(self.selected))
            .and_then(|idx| self.candidates.get(idx))
        {
            let mut out = item.text.clone();
            let consume = item.consume_len.min(self.raw.len());
            let remainder = self.raw[consume..].replace('\'', "");
            if !remainder.is_empty() {
                out.push_str(&remainder);
            }
            out
        } else {
            self.raw.replace('\'', "")
        };
        text.push_str(suffix);
        self.clear_composition();
        EngineAction::CommitUnicode(text)
    }

    fn commit_raw_ascii(&mut self) -> EngineAction {
        let text = self.raw.replace('\'', "");
        self.clear_composition();
        if text.is_empty() {
            EngineAction::Swallow
        } else {
            EngineAction::CommitUnicode(text)
        }
    }
}

impl InputEngine for ZhPinyinEngine {
    fn descriptor(&self) -> EngineDescriptor {
        DESCRIPTOR
    }

    fn handle_key(&mut self, key: EngineKey) -> EngineAction {
        let composing = !self.raw.is_empty();
        match key {
            EngineKey::Char(ch @ 'a'..='z') => {
                if self.raw.len() < MAX_PREEDIT_LEN {
                    self.raw.push(ch);
                    self.refresh_candidates();
                }
                EngineAction::Swallow
            }
            EngineKey::Char('\'') if composing => {
                if !self.raw.ends_with('\'') && self.raw.len() < MAX_PREEDIT_LEN {
                    self.raw.push('\'');
                    self.refresh_candidates();
                }
                EngineAction::Swallow
            }
            EngineKey::Char(d @ '1'..='9') if composing => {
                let index = usize::from(d as u8 - b'1');
                self.select_candidate(index)
                    .unwrap_or(EngineAction::Swallow)
            }
            EngineKey::Char('0') if composing => self.commit_selected_with_suffix("0"),
            EngineKey::Char(ch @ 'A'..='Z') if composing => {
                let mut buf = [0u8; 4];
                self.commit_selected_with_suffix(ch.encode_utf8(&mut buf))
            }
            EngineKey::Char('-') | EngineKey::PageUp if composing => {
                self.prev_page();
                EngineAction::Swallow
            }
            EngineKey::Char('=') | EngineKey::PageDown if composing => {
                self.next_page();
                EngineAction::Swallow
            }
            EngineKey::Char(ch) => {
                if let Some(punct) = self.map_punctuation(ch) {
                    if composing {
                        self.commit_selected_with_suffix(punct)
                    } else {
                        EngineAction::CommitUnicode(punct.to_string())
                    }
                } else if composing {
                    EngineAction::Swallow
                } else {
                    EngineAction::PassThrough
                }
            }
            EngineKey::Up | EngineKey::Left if composing => {
                self.move_selection_prev();
                EngineAction::Swallow
            }
            EngineKey::Down | EngineKey::Right if composing => {
                self.move_selection_next();
                EngineAction::Swallow
            }
            EngineKey::Space if composing => self
                .select_candidate(self.selected)
                .unwrap_or_else(|| self.commit_raw_ascii()),
            EngineKey::Enter { .. } if composing => self.commit_raw_ascii(),
            EngineKey::Backspace if composing => {
                self.raw.pop();
                if self.raw.is_empty() {
                    self.clear_composition();
                } else {
                    self.refresh_candidates();
                }
                EngineAction::Swallow
            }
            EngineKey::Escape if composing => {
                self.clear_composition();
                EngineAction::Swallow
            }
            _ if composing => EngineAction::Swallow,
            _ => EngineAction::PassThrough,
        }
    }

    fn flush(&mut self) {
        self.clear_composition();
        self.quote_open = false;
    }

    fn is_composing(&self) -> bool {
        !self.raw.is_empty()
    }

    fn candidate_state(&self) -> Option<CandidateState> {
        if self.raw.is_empty() {
            return None;
        }
        Some(CandidateState {
            engine_id: ENGINE_ZH_PINYIN.to_string(),
            preedit: self.display_preedit.clone(),
            candidates: self
                .current_page_slice()
                .iter()
                .map(|item| item.text.clone())
                .collect(),
            selected: self.selected,
            page: self.page,
            total_pages: self.total_pages(),
        })
    }

    fn select_candidate(&mut self, index: usize) -> Option<EngineAction> {
        if self.raw.is_empty() || index >= PAGE_SIZE {
            return None;
        }
        let global_idx = self.page.checked_mul(PAGE_SIZE)?.checked_add(index)?;
        let item = self.candidates.get(global_idx)?.clone();
        let consume = item.consume_len.min(self.raw.len());
        let remainder = self.raw[consume..].trim_start_matches('\'').to_string();
        self.raw = remainder;
        if self.raw.is_empty() {
            self.clear_composition();
        } else {
            self.refresh_candidates();
        }
        Some(EngineAction::CommitUnicode(item.text))
    }
}

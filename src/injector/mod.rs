pub mod keymap;
pub mod unicode_kb;
pub mod virtual_kb;

use std::io;
use std::time::Duration;

use crate::config::BrowserSafeStrategy;
use crate::router::OutputOp;

use self::unicode_kb::UnicodeVirtualKeyboard;
pub use self::virtual_kb::{InjectorError, PhysicalModState, VirtualKeyboard};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DispatchSummary {
    pub uinput_events: u64,
    pub vk_diffs: u64,
    pub vk_taps: u64,
    pub unicode_commits: u64,
    pub unsupported_char: Option<char>,
}

pub trait StaticVkBackend {
    fn sync_keymap(&mut self, phys: PhysicalModState) -> Result<(), InjectorError>;
    fn emit_diff(
        &mut self,
        backspaces: usize,
        text: &str,
        phys: PhysicalModState,
    ) -> Result<(), InjectorError>;
    fn emit_browser_safe_diff(
        &mut self,
        backspaces: usize,
        text: &str,
        strategy: BrowserSafeStrategy,
        phys: PhysicalModState,
    ) -> Result<(), InjectorError>;
    fn emit_key_tap(
        &mut self,
        evdev_code: u16,
        shift: bool,
        phys: PhysicalModState,
    ) -> Result<(), InjectorError>;
    fn roundtrip(&mut self) -> Result<(), InjectorError>;
}

pub trait UnicodeVkBackend: Sized {
    fn connect() -> Result<Self, InjectorError>;
    fn emit_text(&mut self, text: &str) -> Result<(), InjectorError>;
    fn roundtrip(&mut self) -> Result<(), InjectorError>;
}

impl StaticVkBackend for VirtualKeyboard {
    fn sync_keymap(&mut self, phys: PhysicalModState) -> Result<(), InjectorError> {
        VirtualKeyboard::sync_keymap(self, phys)
    }

    fn emit_diff(
        &mut self,
        backspaces: usize,
        text: &str,
        phys: PhysicalModState,
    ) -> Result<(), InjectorError> {
        VirtualKeyboard::emit_diff_with_mods(self, backspaces, text, phys)
    }

    fn emit_browser_safe_diff(
        &mut self,
        backspaces: usize,
        text: &str,
        strategy: BrowserSafeStrategy,
        phys: PhysicalModState,
    ) -> Result<(), InjectorError> {
        VirtualKeyboard::emit_browser_safe_diff(self, backspaces, text, strategy, phys)
    }

    fn emit_key_tap(
        &mut self,
        evdev_code: u16,
        shift: bool,
        phys: PhysicalModState,
    ) -> Result<(), InjectorError> {
        VirtualKeyboard::emit_key_tap(self, evdev_code, shift, phys)
    }

    fn roundtrip(&mut self) -> Result<(), InjectorError> {
        VirtualKeyboard::roundtrip(self)
    }
}

impl UnicodeVkBackend for UnicodeVirtualKeyboard {
    fn connect() -> Result<Self, InjectorError> {
        UnicodeVirtualKeyboard::connect()
    }

    fn emit_text(&mut self, text: &str) -> Result<(), InjectorError> {
        UnicodeVirtualKeyboard::emit_text(self, text)
    }

    fn roundtrip(&mut self) -> Result<(), InjectorError> {
        UnicodeVirtualKeyboard::roundtrip(self)
    }
}

pub struct DeliveryCore<V, U> {
    vi_vk: V,
    vi_keymap_synced: bool,
    has_unflushed_wayland_op: bool,
    unicode_vk: Option<U>,
}

impl<V: StaticVkBackend, U: UnicodeVkBackend> DeliveryCore<V, U> {
    pub fn new(vi_vk: V) -> Self {
        Self {
            vi_vk,
            vi_keymap_synced: false,
            has_unflushed_wayland_op: false,
            unicode_vk: None,
        }
    }

    pub fn vi_vk(&self) -> &V {
        &self.vi_vk
    }

    pub fn unicode_vk(&self) -> Option<&U> {
        self.unicode_vk.as_ref()
    }

    pub const fn is_vi_keymap_synced(&self) -> bool {
        self.vi_keymap_synced
    }

    pub fn on_focus_changed(&mut self) {
        self.vi_keymap_synced = false;
    }

    pub fn on_uinput_key(&mut self) {
        self.vi_keymap_synced = false;
    }

    pub fn on_engine_changed(&mut self) {
        self.vi_keymap_synced = false;
    }

    fn ensure_vi_keymap_synced(&mut self, phys: PhysicalModState) -> Result<(), InjectorError> {
        if !self.vi_keymap_synced {
            self.vi_vk.sync_keymap(phys)?;
            self.vi_keymap_synced = true;
        }
        Ok(())
    }

    pub fn emit_vk_diff(
        &mut self,
        backspaces: usize,
        text: &str,
        browser_safe: bool,
        strategy: BrowserSafeStrategy,
        phys: PhysicalModState,
    ) -> Result<(), InjectorError> {
        self.ensure_vi_keymap_synced(phys)?;
        if browser_safe && backspaces > 0 {
            self.vi_vk
                .emit_browser_safe_diff(backspaces, text, strategy, phys)
        } else {
            self.vi_vk.emit_diff(backspaces, text, phys)
        }
    }

    pub fn emit_vk_key_tap(
        &mut self,
        evdev_code: u16,
        shift: bool,
        phys: PhysicalModState,
    ) -> Result<(), InjectorError> {
        self.ensure_vi_keymap_synced(phys)?;
        self.vi_vk.emit_key_tap(evdev_code, shift, phys)
    }

    pub fn emit_unicode_commit(
        &mut self,
        text: &str,
        _phys: PhysicalModState,
    ) -> Result<(), InjectorError> {
        if text.is_empty() {
            return Ok(());
        }
        if self.vi_keymap_synced || self.has_unflushed_wayland_op {
            self.vi_vk.roundtrip()?;
            self.has_unflushed_wayland_op = false;
        }
        if self.unicode_vk.is_none() {
            self.unicode_vk = Some(U::connect()?);
        }
        self.vi_keymap_synced = false;
        if let Some(unicode_vk) = self.unicode_vk.as_mut() {
            unicode_vk.emit_text(text)?;
            unicode_vk.roundtrip()?;
        }
        Ok(())
    }

    pub fn dispatch_ops(
        &mut self,
        ops: &mut Vec<OutputOp>,
        browser_safe_strategy: BrowserSafeStrategy,
        phys: PhysicalModState,
        mut emit_uinput: impl FnMut(u16, i32) -> io::Result<()>,
    ) -> io::Result<DispatchSummary> {
        let mut summary = DispatchSummary::default();

        for op in ops.drain(..) {
            match op {
                OutputOp::UinputKey { code, value } => {
                    if self.has_unflushed_wayland_op {
                        self.vi_vk
                            .roundtrip()
                            .map_err(|err| io::Error::other(err.to_string()))?;
                        self.has_unflushed_wayland_op = false;
                    }
                    emit_uinput(code, value)?;
                    self.on_uinput_key();
                    summary.uinput_events += 1;
                }
                OutputOp::VkDiff {
                    backspaces,
                    text,
                    browser_safe,
                } => match self.emit_vk_diff(
                    backspaces,
                    &text,
                    browser_safe,
                    browser_safe_strategy,
                    phys,
                ) {
                    Ok(()) => {
                        summary.vk_diffs += 1;
                        self.has_unflushed_wayland_op = true;
                    }
                    Err(InjectorError::UnsupportedChar(ch)) => {
                        summary.unsupported_char = Some(ch);
                    }
                    Err(err) => {
                        return Err(io::Error::other(err.to_string()));
                    }
                },
                OutputOp::VkKeyTap { evdev_code, shift } => {
                    self.emit_vk_key_tap(evdev_code, shift, phys)
                        .map_err(|err| io::Error::other(err.to_string()))?;
                    summary.vk_taps += 1;
                    self.has_unflushed_wayland_op = true;
                }
                OutputOp::UnicodeCommit(text) => {
                    if !text.is_empty() {
                        self.emit_unicode_commit(&text, phys)
                            .map_err(|err| io::Error::other(err.to_string()))?;
                        summary.unicode_commits += 1;
                        self.has_unflushed_wayland_op = false;
                    }
                }
            }
        }

        Ok(summary)
    }
}

pub struct DeliveryDispatcher(DeliveryCore<VirtualKeyboard, UnicodeVirtualKeyboard>);

impl DeliveryDispatcher {
    pub fn connect() -> Result<(Self, Duration), InjectorError> {
        Self::connect_with_mods(PhysicalModState::default())
    }

    pub fn connect_with_mods(
        initial_mods: PhysicalModState,
    ) -> Result<(Self, Duration), InjectorError> {
        let (vi_vk, upload_dur) = VirtualKeyboard::connect_with_mods(initial_mods)?;
        Ok((Self(DeliveryCore::new(vi_vk)), upload_dur))
    }

    pub const fn is_vi_keymap_synced(&self) -> bool {
        self.0.is_vi_keymap_synced()
    }

    pub fn on_focus_changed(&mut self) {
        self.0.on_focus_changed();
    }

    pub fn on_uinput_key(&mut self) {
        self.0.on_uinput_key();
    }

    pub fn on_engine_changed(&mut self) {
        self.0.on_engine_changed();
    }

    pub fn emit_vk_diff(
        &mut self,
        backspaces: usize,
        text: &str,
        browser_safe: bool,
        strategy: BrowserSafeStrategy,
        phys: PhysicalModState,
    ) -> Result<(), InjectorError> {
        self.0
            .emit_vk_diff(backspaces, text, browser_safe, strategy, phys)
    }

    pub fn emit_vk_key_tap(
        &mut self,
        evdev_code: u16,
        shift: bool,
        phys: PhysicalModState,
    ) -> Result<(), InjectorError> {
        self.0.emit_vk_key_tap(evdev_code, shift, phys)
    }

    pub fn emit_unicode_commit(
        &mut self,
        text: &str,
        phys: PhysicalModState,
    ) -> Result<(), InjectorError> {
        self.0.emit_unicode_commit(text, phys)
    }

    pub fn dispatch_ops(
        &mut self,
        ops: &mut Vec<OutputOp>,
        browser_safe_strategy: BrowserSafeStrategy,
        phys: PhysicalModState,
        emit_uinput: impl FnMut(u16, i32) -> io::Result<()>,
    ) -> io::Result<DispatchSummary> {
        self.0
            .dispatch_ops(ops, browser_safe_strategy, phys, emit_uinput)
    }
}

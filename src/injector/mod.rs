pub mod keymap;
pub mod unicode_kb;
pub mod virtual_kb;

use std::time::Duration;

use crate::config::BrowserSafeStrategy;

use self::unicode_kb::UnicodeVirtualKeyboard;
use self::virtual_kb::{InjectorError, VirtualKeyboard};

pub struct DeliveryDispatcher {
    vi_vk: VirtualKeyboard,
    vi_keymap_synced: bool,
    unicode_vk: Option<UnicodeVirtualKeyboard>,
}

impl DeliveryDispatcher {
    pub fn connect() -> Result<(Self, Duration), InjectorError> {
        let (vi_vk, upload_dur) = VirtualKeyboard::connect()?;
        Ok((
            Self {
                vi_vk,
                vi_keymap_synced: false,
                unicode_vk: None,
            },
            upload_dur,
        ))
    }

    pub fn on_focus_changed(&mut self) {
        self.vi_keymap_synced = false;
    }

    fn ensure_vi_keymap_synced(&mut self) -> Result<(), InjectorError> {
        if !self.vi_keymap_synced {
            self.vi_vk.sync_keymap()?;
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
    ) -> Result<(), InjectorError> {
        self.ensure_vi_keymap_synced()?;
        if browser_safe && backspaces > 0 {
            self.vi_vk
                .emit_browser_safe_diff(backspaces, text, strategy)
        } else {
            self.vi_vk.emit_diff(backspaces, text)
        }
    }

    pub fn emit_vk_key_tap(&mut self, evdev_code: u16, shift: bool) -> Result<(), InjectorError> {
        self.ensure_vi_keymap_synced()?;
        self.vi_vk.emit_key_tap(evdev_code, shift)
    }

    pub fn emit_unicode_commit(&mut self, text: &str) -> Result<(), InjectorError> {
        if text.is_empty() {
            return Ok(());
        }
        if self.vi_keymap_synced {
            self.vi_vk.roundtrip()?;
        }
        if self.unicode_vk.is_none() {
            self.unicode_vk = Some(UnicodeVirtualKeyboard::connect()?);
        }
        self.vi_keymap_synced = false;
        if let Some(unicode_vk) = self.unicode_vk.as_mut() {
            unicode_vk.emit_text(text)?;
            unicode_vk.roundtrip()?;
        }
        Ok(())
    }
}

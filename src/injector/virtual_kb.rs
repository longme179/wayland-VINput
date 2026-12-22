use std::fmt;
use std::io;
use std::os::fd::AsFd;
use std::process;
use std::time::{Duration, Instant};

use wayland_client::backend::WaylandError;
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{
    ConnectError, Connection, Dispatch, DispatchError, EventQueue, QueueHandle, delegate_noop,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};

use super::keymap::{
    EVDEV_BACKSPACE, EVDEV_LEFT, EVDEV_LEFTSHIFT, EVDEV_LVL5, EVDEV_RIGHTALT, EVDEV_SPACE,
    LevelShift, build_xkb_keymap_with_group_name, lookup_char, write_keymap_memfd,
};
use crate::config::BrowserSafeStrategy;
use crate::types::ModifierMask;

const KEYMAP_FORMAT_XKB_V1: u32 = 1;
const KEY_STATE_RELEASED: u32 = 0;
const KEY_STATE_PRESSED: u32 = 1;

#[derive(Debug)]
pub enum InjectorError {
    WaylandConnect(ConnectError),
    WaylandDispatch(DispatchError),
    WaylandFlush(WaylandError),
    MissingSeat,
    MissingVirtualKeyboardManager,
    KeymapMemfd(io::Error),
    UnsupportedChar(char),
}

impl fmt::Display for InjectorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WaylandConnect(err) => write!(f, "failed to connect to Wayland display: {err}"),
            Self::WaylandDispatch(err) => write!(f, "Wayland event dispatch failed: {err}"),
            Self::WaylandFlush(err) => write!(f, "Wayland connection flush failed: {err}"),
            Self::MissingSeat => write!(f, "compositor did not advertise wl_seat"),
            Self::MissingVirtualKeyboardManager => {
                write!(
                    f,
                    "compositor did not advertise zwp_virtual_keyboard_manager_v1"
                )
            }
            Self::KeymapMemfd(err) => write!(f, "failed to create keymap memfd: {err}"),
            Self::UnsupportedChar(ch) => {
                write!(f, "character '{ch}' (U+{:04X}) has no keymap entry", *ch as u32)
            }
        }
    }
}

impl std::error::Error for InjectorError {}

#[derive(Default)]
struct AppState {
    seat: Option<wl_seat::WlSeat>,
    vk_manager: Option<ZwpVirtualKeyboardManagerV1>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for AppState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name, interface, ..
        } = event
        {
            match interface.as_str() {
                "wl_seat" if state.seat.is_none() => {
                    state.seat = Some(registry.bind::<wl_seat::WlSeat, _, _>(name, 1, qh, ()));
                }
                "zwp_virtual_keyboard_manager_v1" if state.vk_manager.is_none() => {
                    state.vk_manager = Some(
                        registry.bind::<ZwpVirtualKeyboardManagerV1, _, _>(name, 1, qh, ()),
                    );
                }
                _ => {}
            }
        }
    }
}

delegate_noop!(AppState: ignore wl_seat::WlSeat);
delegate_noop!(AppState: ignore ZwpVirtualKeyboardManagerV1);
delegate_noop!(AppState: ignore ZwpVirtualKeyboardV1);

pub struct VirtualKeyboard {
    conn: Connection,
    event_queue: EventQueue<AppState>,
    state: AppState,
    vk: ZwpVirtualKeyboardV1,
    keymap_variants: [String; 2],
    keymap_slot: usize,
    start_time: Instant,
    shift_down: bool,
    level_shift: LevelShift,
}

impl VirtualKeyboard {
    pub fn connect() -> Result<(Self, Duration), InjectorError> {
        let conn = Connection::connect_to_env().map_err(InjectorError::WaylandConnect)?;
        let mut event_queue = conn.new_event_queue::<AppState>();
        let qh = event_queue.handle();
        let _registry = conn.display().get_registry(&qh, ());

        let mut state = AppState::default();
        event_queue
            .roundtrip(&mut state)
            .map_err(InjectorError::WaylandDispatch)?;

        let seat = state.seat.clone().ok_or(InjectorError::MissingSeat)?;
        let vk_manager = state
            .vk_manager
            .clone()
            .ok_or(InjectorError::MissingVirtualKeyboardManager)?;

        let vk = vk_manager.create_virtual_keyboard(&seat, &qh, ());

        let pid = process::id();
        let keymap_variants = [
            build_xkb_keymap_with_group_name(&format!("US-Vietnamese-{pid}-0")),
            build_xkb_keymap_with_group_name(&format!("US-Vietnamese-{pid}-1")),
        ];

        let upload_start = Instant::now();
        let (fd, size) =
            write_keymap_memfd(&keymap_variants[0]).map_err(InjectorError::KeymapMemfd)?;
        vk.keymap(KEYMAP_FORMAT_XKB_V1, fd.as_fd(), size);
        vk.modifiers(0, 0, 0, 0);
        event_queue
            .roundtrip(&mut state)
            .map_err(InjectorError::WaylandDispatch)?;
        let upload_duration = upload_start.elapsed();

        Ok((
            Self {
                conn,
                event_queue,
                state,
                vk,
                keymap_variants,
                keymap_slot: 0,
                start_time: Instant::now(),
                shift_down: false,
                level_shift: LevelShift::Base,
            },
            upload_duration,
        ))
    }

    pub fn sync_keymap(&mut self) -> Result<(), InjectorError> {
        self.reset_modifiers();
        self.keymap_slot ^= 1;
        let (fd, size) = write_keymap_memfd(&self.keymap_variants[self.keymap_slot])
            .map_err(InjectorError::KeymapMemfd)?;
        self.vk.keymap(KEYMAP_FORMAT_XKB_V1, fd.as_fd(), size);
        self.vk.modifiers(0, 0, 0, 0);
        self.conn.flush().map_err(InjectorError::WaylandFlush)
    }

    pub fn emit_backspace(&mut self, count: usize) -> Result<(), InjectorError> {
        self.emit_diff(count, "")
    }

    pub fn emit_text(&mut self, text: &str) -> Result<(), InjectorError> {
        self.emit_diff(0, text)
    }

    pub fn emit_diff(&mut self, backspaces: usize, text: &str) -> Result<(), InjectorError> {
        let specs: Vec<_> = text
            .chars()
            .map(|ch| lookup_char(ch).ok_or(InjectorError::UnsupportedChar(ch)))
            .collect::<Result<_, _>>()?;

        if backspaces > 0 {
            self.reset_modifiers();
            for _ in 0..backspaces {
                self.tap_key(EVDEV_BACKSPACE);
            }
        }

        for spec in specs {
            self.set_mods(spec.needs_shift, spec.level_shift);
            self.tap_key(spec.evdev_code);
        }

        if self.shift_down || self.level_shift != LevelShift::Base {
            self.reset_modifiers();
        }

        self.conn.flush().map_err(InjectorError::WaylandFlush)
    }

    pub fn emit_browser_safe_diff(
        &mut self,
        backspaces: usize,
        text: &str,
        strategy: BrowserSafeStrategy,
    ) -> Result<(), InjectorError> {
        if backspaces == 0 {
            return self.emit_diff(0, text);
        }

        let specs: Vec<_> = text
            .chars()
            .map(|ch| lookup_char(ch).ok_or(InjectorError::UnsupportedChar(ch)))
            .collect::<Result<_, _>>()?;

        match strategy {
            BrowserSafeStrategy::SpaceBackspace => {
                self.reset_modifiers();
                self.tap_key(EVDEV_SPACE);
                for _ in 0..=backspaces {
                    self.tap_key(EVDEV_BACKSPACE);
                }
                for spec in specs {
                    self.set_mods(spec.needs_shift, spec.level_shift);
                    self.tap_key(spec.evdev_code);
                }
                if self.shift_down || self.level_shift != LevelShift::Base {
                    self.reset_modifiers();
                }
            }
            BrowserSafeStrategy::ShiftLeft => {
                self.reset_modifiers();
                self.set_mods(true, LevelShift::Base);
                for _ in 0..backspaces {
                    self.tap_key(EVDEV_LEFT);
                }
                self.reset_modifiers();
                if specs.is_empty() {
                    self.tap_key(EVDEV_BACKSPACE);
                } else {
                    for spec in specs {
                        self.set_mods(spec.needs_shift, spec.level_shift);
                        self.tap_key(spec.evdev_code);
                    }
                    if self.shift_down || self.level_shift != LevelShift::Base {
                        self.reset_modifiers();
                    }
                }
            }
        }

        self.conn.flush().map_err(InjectorError::WaylandFlush)
    }

    pub fn emit_key_tap(&mut self, evdev_code: u16, shift: bool) -> Result<(), InjectorError> {
        self.set_mods(shift, LevelShift::Base);
        self.tap_key(evdev_code);
        if self.shift_down || self.level_shift != LevelShift::Base {
            self.reset_modifiers();
        }
        self.conn.flush().map_err(InjectorError::WaylandFlush)
    }

    pub fn roundtrip(&mut self) -> Result<(), InjectorError> {
        self.event_queue
            .roundtrip(&mut self.state)
            .map_err(InjectorError::WaylandDispatch)?;
        Ok(())
    }

    fn timestamp_ms(&self) -> u32 {
        self.start_time.elapsed().as_millis() as u32
    }

    fn reset_modifiers(&mut self) {
        self.release_level_key();
        if self.shift_down {
            self.key_event(EVDEV_LEFTSHIFT, KEY_STATE_RELEASED);
            self.shift_down = false;
        }
        self.vk.modifiers(0, 0, 0, 0);
    }

    fn set_mods(&mut self, shift: bool, level_shift: LevelShift) {
        if self.shift_down == shift && self.level_shift == level_shift {
            return;
        }
        if self.level_shift != level_shift {
            self.release_level_key();
        }
        if self.shift_down && !shift {
            self.key_event(EVDEV_LEFTSHIFT, KEY_STATE_RELEASED);
            self.shift_down = false;
        }
        if !self.shift_down && shift {
            self.key_event(EVDEV_LEFTSHIFT, KEY_STATE_PRESSED);
            self.shift_down = true;
        }
        if self.level_shift != level_shift {
            match level_shift {
                LevelShift::Base => {}
                LevelShift::Level3 => self.key_event(EVDEV_RIGHTALT, KEY_STATE_PRESSED),
                LevelShift::Level5 => self.key_event(EVDEV_LVL5, KEY_STATE_PRESSED),
            }
            self.level_shift = level_shift;
        }
        let mut mods = self.level_shift.xkb_mod_mask();
        if self.shift_down {
            mods |= ModifierMask::SHIFT.xkb_mods_depressed();
        }
        self.vk.modifiers(mods, 0, 0, 0);
    }

    fn release_level_key(&mut self) {
        match self.level_shift {
            LevelShift::Base => {}
            LevelShift::Level3 => self.key_event(EVDEV_RIGHTALT, KEY_STATE_RELEASED),
            LevelShift::Level5 => self.key_event(EVDEV_LVL5, KEY_STATE_RELEASED),
        }
        self.level_shift = LevelShift::Base;
    }

    fn key_event(&self, evdev_code: u16, state: u32) {
        self.vk.key(self.timestamp_ms(), u32::from(evdev_code), state);
    }

    fn tap_key(&self, evdev_code: u16) {
        let time = self.timestamp_ms();
        let code = u32::from(evdev_code);
        self.vk.key(time, code, KEY_STATE_PRESSED);
        self.vk.key(time, code, KEY_STATE_RELEASED);
    }
}

impl Drop for VirtualKeyboard {
    fn drop(&mut self) {
        self.reset_modifiers();
        let _ = self.conn.flush();
        self.vk.destroy();
        let _ = self.conn.flush();
    }
}

use std::fmt;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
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
pub const XKB_MOD_LOCK: u32 = 1 << 1;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PhysicalModState {
    pub modifiers: ModifierMask,
    pub caps_lock: bool,
}

impl PhysicalModState {
    pub const fn new(modifiers: ModifierMask, caps_lock: bool) -> Self {
        Self {
            modifiers,
            caps_lock,
        }
    }

    pub const fn from_shift_caps(shift: bool, caps_lock: bool) -> Self {
        Self {
            modifiers: if shift {
                ModifierMask::SHIFT
            } else {
                ModifierMask::NONE
            },
            caps_lock,
        }
    }

    pub const fn depressed_mask(self) -> u32 {
        self.modifiers.xkb_mods_depressed()
    }

    pub const fn locked_mask(self) -> u32 {
        if self.caps_lock { XKB_MOD_LOCK } else { 0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VkModOp {
    Key { evdev_code: u16, state: u32 },
    Modifiers { depressed: u32, locked: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VkModifierState {
    shift_down: bool,
    level_shift: LevelShift,
    sent_depressed: u32,
    sent_locked: u32,
    last_physical: PhysicalModState,
}

impl Default for VkModifierState {
    fn default() -> Self {
        Self::new()
    }
}

impl VkModifierState {
    pub const fn new() -> Self {
        Self {
            shift_down: false,
            level_shift: LevelShift::Base,
            sent_depressed: 0,
            sent_locked: 0,
            last_physical: PhysicalModState {
                modifiers: ModifierMask::NONE,
                caps_lock: false,
            },
        }
    }

    pub const fn last_physical(&self) -> PhysicalModState {
        self.last_physical
    }

    pub fn release_synthetic_keys(&mut self, mut emit: impl FnMut(VkModOp)) -> bool {
        let mut released = false;
        match self.level_shift {
            LevelShift::Base => {}
            LevelShift::Level3 => {
                emit(VkModOp::Key {
                    evdev_code: EVDEV_RIGHTALT,
                    state: KEY_STATE_RELEASED,
                });
                released = true;
            }
            LevelShift::Level5 => {
                emit(VkModOp::Key {
                    evdev_code: EVDEV_LVL5,
                    state: KEY_STATE_RELEASED,
                });
                released = true;
            }
        }
        self.level_shift = LevelShift::Base;
        if self.shift_down {
            emit(VkModOp::Key {
                evdev_code: EVDEV_LEFTSHIFT,
                state: KEY_STATE_RELEASED,
            });
            self.shift_down = false;
            released = true;
        }
        released
    }

    pub fn set_after_keymap(&mut self, phys: PhysicalModState, mut emit: impl FnMut(VkModOp)) {
        self.last_physical = phys;
        let depressed = phys.depressed_mask();
        let locked = phys.locked_mask();
        emit(VkModOp::Modifiers { depressed, locked });
        self.sent_depressed = depressed;
        self.sent_locked = locked;
    }

    pub fn reset_synthetic(&mut self, mut emit: impl FnMut(VkModOp)) {
        let released = self.release_synthetic_keys(&mut emit);
        if released || self.sent_depressed != 0 || self.sent_locked != 0 {
            emit(VkModOp::Modifiers {
                depressed: 0,
                locked: 0,
            });
            self.sent_depressed = 0;
            self.sent_locked = 0;
        }
    }

    pub fn set_synthetic(
        &mut self,
        shift: bool,
        level_shift: LevelShift,
        mut emit: impl FnMut(VkModOp),
    ) {
        let mut changed_keys = false;
        if self.level_shift != level_shift {
            match self.level_shift {
                LevelShift::Base => {}
                LevelShift::Level3 => {
                    emit(VkModOp::Key {
                        evdev_code: EVDEV_RIGHTALT,
                        state: KEY_STATE_RELEASED,
                    });
                    changed_keys = true;
                }
                LevelShift::Level5 => {
                    emit(VkModOp::Key {
                        evdev_code: EVDEV_LVL5,
                        state: KEY_STATE_RELEASED,
                    });
                    changed_keys = true;
                }
            }
            self.level_shift = LevelShift::Base;
        }
        if self.shift_down && !shift {
            emit(VkModOp::Key {
                evdev_code: EVDEV_LEFTSHIFT,
                state: KEY_STATE_RELEASED,
            });
            self.shift_down = false;
            changed_keys = true;
        }
        if !self.shift_down && shift {
            emit(VkModOp::Key {
                evdev_code: EVDEV_LEFTSHIFT,
                state: KEY_STATE_PRESSED,
            });
            self.shift_down = true;
            changed_keys = true;
        }
        if self.level_shift != level_shift {
            match level_shift {
                LevelShift::Base => {}
                LevelShift::Level3 => {
                    emit(VkModOp::Key {
                        evdev_code: EVDEV_RIGHTALT,
                        state: KEY_STATE_PRESSED,
                    });
                    changed_keys = true;
                }
                LevelShift::Level5 => {
                    emit(VkModOp::Key {
                        evdev_code: EVDEV_LVL5,
                        state: KEY_STATE_PRESSED,
                    });
                    changed_keys = true;
                }
            }
            self.level_shift = level_shift;
        }
        let mut mods = self.level_shift.xkb_mod_mask();
        if self.shift_down {
            mods |= ModifierMask::SHIFT.xkb_mods_depressed();
        }
        if changed_keys || self.sent_depressed != mods || self.sent_locked != 0 {
            emit(VkModOp::Modifiers {
                depressed: mods,
                locked: 0,
            });
            self.sent_depressed = mods;
            self.sent_locked = 0;
        }
    }

    pub fn restore_physical(&mut self, phys: PhysicalModState, mut emit: impl FnMut(VkModOp)) {
        self.last_physical = phys;
        let released = self.release_synthetic_keys(&mut emit);
        let depressed = phys.depressed_mask();
        let locked = phys.locked_mask();
        if released || self.sent_depressed != depressed || self.sent_locked != locked {
            emit(VkModOp::Modifiers { depressed, locked });
            self.sent_depressed = depressed;
            self.sent_locked = locked;
        }
    }

    pub fn on_drop(&mut self, emit: impl FnMut(VkModOp)) {
        let phys = PhysicalModState::new(ModifierMask::NONE, self.last_physical.caps_lock);
        self.restore_physical(phys, emit);
    }
}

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
    keymap_memfds: [(OwnedFd, u32); 2],
    keymap_slot: usize,
    start_time: Instant,
    mods: VkModifierState,
}

impl VirtualKeyboard {
    pub fn connect() -> Result<(Self, Duration), InjectorError> {
        Self::connect_with_mods(PhysicalModState::default())
    }

    pub fn connect_with_mods(
        initial_mods: PhysicalModState,
    ) -> Result<(Self, Duration), InjectorError> {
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
        let keymap_0 = build_xkb_keymap_with_group_name(&format!("US-Vietnamese-{pid}-0"));
        let keymap_1 = build_xkb_keymap_with_group_name(&format!("US-Vietnamese-{pid}-1"));
        let memfd_0 = write_keymap_memfd(&keymap_0).map_err(InjectorError::KeymapMemfd)?;
        let memfd_1 = write_keymap_memfd(&keymap_1).map_err(InjectorError::KeymapMemfd)?;
        let keymap_memfds = [memfd_0, memfd_1];

        let mut mods = VkModifierState::new();
        let upload_start = Instant::now();
        vk.keymap(KEYMAP_FORMAT_XKB_V1, keymap_memfds[0].0.as_fd(), keymap_memfds[0].1);
        mods.set_after_keymap(initial_mods, |op| {
            if let VkModOp::Modifiers { depressed, locked } = op {
                vk.modifiers(depressed, 0, locked, 0);
            }
        });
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
                keymap_memfds,
                keymap_slot: 0,
                start_time: Instant::now(),
                mods,
            },
            upload_duration,
        ))
    }

    pub fn sync_keymap(&mut self, phys: PhysicalModState) -> Result<(), InjectorError> {
        let start_time = self.start_time;
        let vk = &self.vk;
        self.mods.release_synthetic_keys(|op| {
            apply_vk_mod_op(vk, start_time, op);
        });
        self.keymap_slot ^= 1;
        let (ref fd, size) = self.keymap_memfds[self.keymap_slot];
        self.vk.keymap(KEYMAP_FORMAT_XKB_V1, fd.as_fd(), size);
        let vk = &self.vk;
        self.mods.set_after_keymap(phys, |op| {
            apply_vk_mod_op(vk, start_time, op);
        });
        self.conn.flush().map_err(InjectorError::WaylandFlush)
    }

    pub fn emit_backspace(&mut self, count: usize) -> Result<(), InjectorError> {
        self.emit_diff(count, "")
    }

    pub fn emit_text(&mut self, text: &str) -> Result<(), InjectorError> {
        self.emit_diff(0, text)
    }

    pub fn emit_diff(&mut self, backspaces: usize, text: &str) -> Result<(), InjectorError> {
        self.emit_diff_with_mods(backspaces, text, PhysicalModState::default())
    }

    pub fn emit_diff_with_mods(
        &mut self,
        backspaces: usize,
        text: &str,
        phys: PhysicalModState,
    ) -> Result<(), InjectorError> {
        let specs: Vec<_> = text
            .chars()
            .map(|ch| lookup_char(ch).ok_or(InjectorError::UnsupportedChar(ch)))
            .collect::<Result<_, _>>()?;

        if backspaces == 0 && specs.is_empty() {
            return Ok(());
        }

        if backspaces > 0 {
            self.reset_synthetic_modifiers();
            for _ in 0..backspaces {
                self.tap_key(EVDEV_BACKSPACE);
            }
        }

        for spec in specs {
            self.set_synthetic_mods(spec.needs_shift, spec.level_shift);
            self.tap_key(spec.evdev_code);
        }

        self.restore_physical_modifiers(phys);
        self.conn.flush().map_err(InjectorError::WaylandFlush)
    }

    pub fn emit_browser_safe_diff(
        &mut self,
        backspaces: usize,
        text: &str,
        strategy: BrowserSafeStrategy,
        phys: PhysicalModState,
    ) -> Result<(), InjectorError> {
        if backspaces == 0 || strategy == BrowserSafeStrategy::Direct {
            return self.emit_diff_with_mods(backspaces, text, phys);
        }

        let specs: Vec<_> = text
            .chars()
            .map(|ch| lookup_char(ch).ok_or(InjectorError::UnsupportedChar(ch)))
            .collect::<Result<_, _>>()?;

        match strategy {
            BrowserSafeStrategy::Direct => unreachable!(),
            BrowserSafeStrategy::SpaceBackspace => {
                self.reset_synthetic_modifiers();
                self.tap_key(EVDEV_SPACE);
                for _ in 0..=backspaces {
                    self.tap_key(EVDEV_BACKSPACE);
                }
                for spec in specs {
                    self.set_synthetic_mods(spec.needs_shift, spec.level_shift);
                    self.tap_key(spec.evdev_code);
                }
                self.restore_physical_modifiers(phys);
            }
            BrowserSafeStrategy::ShiftLeft => {
                self.reset_synthetic_modifiers();
                self.set_synthetic_mods(true, LevelShift::Base);
                for _ in 0..backspaces {
                    self.tap_key(EVDEV_LEFT);
                }
                self.reset_synthetic_modifiers();
                if specs.is_empty() {
                    self.tap_key(EVDEV_BACKSPACE);
                } else {
                    for spec in specs {
                        self.set_synthetic_mods(spec.needs_shift, spec.level_shift);
                        self.tap_key(spec.evdev_code);
                    }
                }
                self.restore_physical_modifiers(phys);
            }
        }

        self.conn.flush().map_err(InjectorError::WaylandFlush)
    }

    pub fn emit_key_tap(
        &mut self,
        evdev_code: u16,
        shift: bool,
        phys: PhysicalModState,
    ) -> Result<(), InjectorError> {
        self.set_synthetic_mods(shift, LevelShift::Base);
        self.tap_key(evdev_code);
        self.restore_physical_modifiers(phys);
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

    fn reset_synthetic_modifiers(&mut self) {
        let start_time = self.start_time;
        let vk = &self.vk;
        self.mods.reset_synthetic(|op| {
            apply_vk_mod_op(vk, start_time, op);
        });
    }

    fn set_synthetic_mods(&mut self, shift: bool, level_shift: LevelShift) {
        let start_time = self.start_time;
        let vk = &self.vk;
        self.mods.set_synthetic(shift, level_shift, |op| {
            apply_vk_mod_op(vk, start_time, op);
        });
    }

    fn restore_physical_modifiers(&mut self, phys: PhysicalModState) {
        let start_time = self.start_time;
        let vk = &self.vk;
        self.mods.restore_physical(phys, |op| {
            apply_vk_mod_op(vk, start_time, op);
        });
    }

    fn tap_key(&self, evdev_code: u16) {
        let time = self.timestamp_ms();
        let code = u32::from(evdev_code);
        self.vk.key(time, code, KEY_STATE_PRESSED);
        self.vk.key(time, code, KEY_STATE_RELEASED);
    }
}

fn apply_vk_mod_op(vk: &ZwpVirtualKeyboardV1, start_time: Instant, op: VkModOp) {
    match op {
        VkModOp::Key { evdev_code, state } => {
            let time = start_time.elapsed().as_millis() as u32;
            vk.key(time, u32::from(evdev_code), state);
        }
        VkModOp::Modifiers { depressed, locked } => {
            vk.modifiers(depressed, 0, locked, 0);
        }
    }
}

impl Drop for VirtualKeyboard {
    fn drop(&mut self) {
        let start_time = self.start_time;
        let vk = &self.vk;
        self.mods.on_drop(|op| {
            apply_vk_mod_op(vk, start_time, op);
        });
        let _ = self.conn.flush();
        self.vk.destroy();
        let _ = self.conn.flush();
    }
}

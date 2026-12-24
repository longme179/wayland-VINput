use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, ErrorKind};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, RawFd};
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::sync::atomic::{AtomicI32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use evdev::uinput::VirtualDevice;
use evdev::{
    AbsoluteAxisCode, AttributeSet, BusType, Device, EventType, InputEvent, InputId, KeyCode,
    LedCode, RelativeAxisCode,
};
use inotify::{EventMask, Inotify, WatchMask};
use rustix::fs::OFlags;

pub const VIRTUAL_DEVICE_NAME: &str = "wayland-vinput-passthrough";
pub const IGNORED_DEVICE_NAMES: &[&str] = &[VIRTUAL_DEVICE_NAME, "Lotus-Uinput-Server"];

const DEV_INPUT_DIR: &str = "/dev/input";
const KEY_RELEASE_TIMEOUT: Duration = Duration::from_millis(500);
const KEY_RELEASE_POLL_INTERVAL: Duration = Duration::from_millis(10);
const MAX_TRACKED_KEYS: usize = 12 * 64;
const MAX_GRABBED_FDS: usize = 32;
const EMPTY_FD: i32 = -1;
const EVIOCGRAB: libc::Ioctl = 0x4004_4590;

const ALPHA_KEYS: [KeyCode; 26] = [
    KeyCode::KEY_A,
    KeyCode::KEY_B,
    KeyCode::KEY_C,
    KeyCode::KEY_D,
    KeyCode::KEY_E,
    KeyCode::KEY_F,
    KeyCode::KEY_G,
    KeyCode::KEY_H,
    KeyCode::KEY_I,
    KeyCode::KEY_J,
    KeyCode::KEY_K,
    KeyCode::KEY_L,
    KeyCode::KEY_M,
    KeyCode::KEY_N,
    KeyCode::KEY_O,
    KeyCode::KEY_P,
    KeyCode::KEY_Q,
    KeyCode::KEY_R,
    KeyCode::KEY_S,
    KeyCode::KEY_T,
    KeyCode::KEY_U,
    KeyCode::KEY_V,
    KeyCode::KEY_W,
    KeyCode::KEY_X,
    KeyCode::KEY_Y,
    KeyCode::KEY_Z,
];

const EXTRA_KEY_RANGES: &[(u16, u16)] = &[
    (0x160, 0x21e),
    (0x230, 0x230),
    (0x240, 0x248),
    (0x250, 0x251),
    (0x260, 0x27a),
];

static GRABBED_FDS: [AtomicI32; MAX_GRABBED_FDS] =
    [const { AtomicI32::new(EMPTY_FD) }; MAX_GRABBED_FDS];
static PANIC_HOOK_ONCE: Once = Once::new();

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceCapabilities {
    pub name: String,
    pub has_ev_key: bool,
    pub has_all_alpha: bool,
    pub has_space: bool,
    pub has_enter: bool,
    pub has_mouse_buttons: bool,
    pub has_touch: bool,
    pub has_scroll_wheel: bool,
    pub has_pointer_axes: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceRole {
    GrabKeyboard,
    WatchPointer,
    Ignore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawKeyEvent {
    pub code: u16,
    pub value: i32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LockLedState {
    pub caps_lock: Option<bool>,
    pub num_lock: Option<bool>,
}

impl LockLedState {
    pub fn merge(&mut self, other: Self) {
        if let Some(on) = other.caps_lock {
            self.caps_lock = Some(self.caps_lock.unwrap_or(false) || on);
        }
        if let Some(on) = other.num_lock {
            self.num_lock = Some(self.num_lock.unwrap_or(false) || on);
        }
    }
}

pub fn is_keyboard_device(caps: &DeviceCapabilities) -> bool {
    !IGNORED_DEVICE_NAMES.contains(&caps.name.as_str())
        && caps.has_ev_key
        && caps.has_all_alpha
        && caps.has_space
        && caps.has_enter
        && !caps.has_pointer_axes
}

pub fn classify_device(caps: &DeviceCapabilities) -> DeviceRole {
    if IGNORED_DEVICE_NAMES.contains(&caps.name.as_str()) {
        return DeviceRole::Ignore;
    }
    if is_keyboard_device(caps) {
        return DeviceRole::GrabKeyboard;
    }
    if caps.has_mouse_buttons || caps.has_touch || caps.has_scroll_wheel {
        return DeviceRole::WatchPointer;
    }
    DeviceRole::Ignore
}

pub fn capabilities_from_evdev(dev: &Device) -> DeviceCapabilities {
    let keys = dev.supported_keys();
    let rels = dev.supported_relative_axes();
    let abs = dev.supported_absolute_axes();

    DeviceCapabilities {
        name: dev.name().unwrap_or_default().to_string(),
        has_ev_key: dev.supported_events().contains(EventType::KEY),
        has_all_alpha: keys.is_some_and(|k| ALPHA_KEYS.iter().all(|&alpha| k.contains(alpha))),
        has_space: keys.is_some_and(|k| k.contains(KeyCode::KEY_SPACE)),
        has_enter: keys.is_some_and(|k| k.contains(KeyCode::KEY_ENTER)),
        has_mouse_buttons: keys.is_some_and(|k| {
            k.contains(KeyCode::BTN_LEFT)
                || k.contains(KeyCode::BTN_RIGHT)
                || k.contains(KeyCode::BTN_MIDDLE)
        }),
        has_touch: keys.is_some_and(|k| k.contains(KeyCode::BTN_TOUCH)),
        has_scroll_wheel: rels.is_some_and(|axes| {
            axes.contains(RelativeAxisCode::REL_WHEEL)
                || axes.contains(RelativeAxisCode::REL_HWHEEL)
                || axes.contains(RelativeAxisCode::REL_WHEEL_HI_RES)
                || axes.contains(RelativeAxisCode::REL_HWHEEL_HI_RES)
        }),
        has_pointer_axes: rels.is_some_and(|axes| {
            axes.contains(RelativeAxisCode::REL_X) || axes.contains(RelativeAxisCode::REL_Y)
        }) || abs.is_some_and(|axes| {
            axes.contains(AbsoluteAxisCode::ABS_X)
                || axes.contains(AbsoluteAxisCode::ABS_Y)
                || axes.contains(AbsoluteAxisCode::ABS_MT_POSITION_X)
        }),
    }
}

pub fn is_pointer_flush_event(ev_type: u16, code: u16, value: i32) -> bool {
    match EventType(ev_type) {
        EventType::KEY => {
            value == 1
                && matches!(
                    KeyCode(code),
                    KeyCode::BTN_LEFT | KeyCode::BTN_RIGHT | KeyCode::BTN_MIDDLE
                )
        }
        EventType::RELATIVE => {
            value != 0
                && matches!(
                    RelativeAxisCode(code),
                    RelativeAxisCode::REL_WHEEL
                        | RelativeAxisCode::REL_HWHEEL
                        | RelativeAxisCode::REL_WHEEL_HI_RES
                        | RelativeAxisCode::REL_HWHEEL_HI_RES
                )
        }
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyBitset([u64; 12]);

impl KeyBitset {
    pub const fn new() -> Self {
        Self([0; 12])
    }

    pub fn set(&mut self, code: u16) {
        let idx = usize::from(code);
        if idx < MAX_TRACKED_KEYS {
            self.0[idx / 64] |= 1u64 << (idx % 64);
        }
    }

    pub fn clear(&mut self, code: u16) {
        let idx = usize::from(code);
        if idx < MAX_TRACKED_KEYS {
            self.0[idx / 64] &= !(1u64 << (idx % 64));
        }
    }

    pub fn contains(&self, code: u16) -> bool {
        let idx = usize::from(code);
        idx < MAX_TRACKED_KEYS && (self.0[idx / 64] & (1u64 << (idx % 64))) != 0
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|&word| word == 0)
    }

    pub fn take_next(&mut self) -> Option<u16> {
        for (word_idx, word) in self.0.iter_mut().enumerate() {
            if *word != 0 {
                let bit = word.trailing_zeros() as usize;
                *word &= *word - 1;
                return Some((word_idx * 64 + bit) as u16);
            }
        }
        None
    }

    pub fn clear_all(&mut self) {
        self.0 = [0; 12];
    }

    pub fn record_key_event(&mut self, code: u16, value: i32) {
        match value {
            1 => self.set(code),
            0 => self.clear(code),
            _ => {}
        }
    }

    pub fn union_with(&mut self, other: Self) {
        for (dst, src) in self.0.iter_mut().zip(other.0) {
            *dst |= src;
        }
    }

    pub fn difference(self, other: Self) -> Self {
        let mut out = [0u64; 12];
        for (idx, word) in out.iter_mut().enumerate() {
            *word = self.0[idx] & !other.0[idx];
        }
        Self(out)
    }
}

pub struct UinputPassthrough {
    device: VirtualDevice,
    pressed_keys: KeyBitset,
}

fn map_uinput_open_error(err: io::Error) -> io::Error {
    let hint = match err.kind() {
        ErrorKind::NotFound => {
            "/dev/uinput not found; load the kernel module with `sudo modprobe uinput`"
        }
        ErrorKind::PermissionDenied => {
            "permission denied opening /dev/uinput; install packaging/99-wayland-vinput.rules and add your user to the `input` group"
        }
        _ => "failed to initialize /dev/uinput virtual keyboard passthrough",
    };
    io::Error::new(err.kind(), format!("{hint}: {err}"))
}

impl UinputPassthrough {
    pub fn create() -> io::Result<Self> {
        let mut keys = AttributeSet::<KeyCode>::new();
        for code in KeyCode::KEY_ESC.code()..=KeyCode::KEY_MICMUTE.code() {
            keys.insert(KeyCode::new(code));
        }
        for &(start, end) in EXTRA_KEY_RANGES {
            for code in start..=end {
                keys.insert(KeyCode::new(code));
            }
        }

        let device = VirtualDevice::builder()
            .map_err(map_uinput_open_error)?
            .name(VIRTUAL_DEVICE_NAME)
            .input_id(InputId::new(BusType::BUS_VIRTUAL, 0x5654, 0x0001, 1))
            .with_keys(&keys)?
            .build()
            .map_err(map_uinput_open_error)?;

        Ok(Self {
            device,
            pressed_keys: KeyBitset::new(),
        })
    }

    pub fn emit_key(&mut self, code: u16, value: i32) -> io::Result<()> {
        let event = InputEvent::new(EventType::KEY.0, code, value);
        self.device.emit(&[event])?;
        self.pressed_keys.record_key_event(code, value);
        Ok(())
    }

    pub fn release_key_if_pressed(&mut self, code: u16) -> io::Result<bool> {
        if !self.pressed_keys.contains(code) {
            return Ok(false);
        }
        self.emit_key(code, 0)?;
        Ok(true)
    }

    pub fn release_all_keys(&mut self) -> io::Result<()> {
        let mut first_err: Option<io::Error> = None;
        while let Some(code) = self.pressed_keys.take_next() {
            let event = InputEvent::new(EventType::KEY.0, code, 0);
            if let Err(err) = self.device.emit(&[event])
                && first_err.is_none()
            {
                first_err = Some(err);
            }
        }
        match first_err {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }
}

impl Drop for UinputPassthrough {
    fn drop(&mut self) {
        let _ = self.release_all_keys();
    }
}

pub fn install_panic_ungrab_hook() {
    PANIC_HOOK_ONCE.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            ungrab_all_registered_fds();
            prev(info);
        }));
    });
}

fn register_grabbed_fd(fd: RawFd) -> Option<usize> {
    for (idx, slot) in GRABBED_FDS.iter().enumerate() {
        if slot
            .compare_exchange(EMPTY_FD, fd, Ordering::SeqCst, Ordering::Relaxed)
            .is_ok()
        {
            return Some(idx);
        }
    }
    None
}

fn unregister_grabbed_fd(slot: Option<usize>, fd: RawFd) {
    if let Some(idx) = slot {
        let _ = GRABBED_FDS[idx].compare_exchange(fd, EMPTY_FD, Ordering::SeqCst, Ordering::Relaxed);
    }
}

fn ungrab_all_registered_fds() {
    let release: libc::c_int = 0;
    for slot in &GRABBED_FDS {
        let fd = slot.swap(EMPTY_FD, Ordering::SeqCst);
        if fd >= 0 {
            unsafe {
                libc::ioctl(fd, EVIOCGRAB, release);
            }
        }
    }
}

fn set_nonblocking<Fd: AsFd>(fd: &Fd) -> io::Result<()> {
    let flags = rustix::fs::fcntl_getfl(fd).map_err(io::Error::from)?;
    rustix::fs::fcntl_setfl(fd, flags | OFlags::NONBLOCK).map_err(io::Error::from)?;
    Ok(())
}

fn wait_until_keys_released(dev: &Device, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        match dev.get_key_state() {
            Ok(state) if state.iter().next().is_none() => break,
            Err(_) => break,
            Ok(_) => {
                if Instant::now() >= deadline {
                    break;
                }
                thread::sleep(KEY_RELEASE_POLL_INTERVAL);
            }
        }
    }
}

fn seed_held_keys(dev: &Device) -> KeyBitset {
    let mut bits = KeyBitset::new();
    if let Ok(state) = dev.get_key_state() {
        for code in state.iter() {
            bits.set(code.code());
        }
    }
    bits
}

fn query_lock_leds(dev: &Device) -> LockLedState {
    let Some(supported) = dev.supported_leds() else {
        return LockLedState::default();
    };
    let has_capsl = supported.contains(LedCode::LED_CAPSL);
    let has_numl = supported.contains(LedCode::LED_NUML);
    if !has_capsl && !has_numl {
        return LockLedState::default();
    }
    let Ok(leds) = dev.get_led_state() else {
        return LockLedState::default();
    };
    LockLedState {
        caps_lock: has_capsl.then(|| leds.contains(LedCode::LED_CAPSL)),
        num_lock: has_numl.then(|| leds.contains(LedCode::LED_NUML)),
    }
}

fn is_event_device_node(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix("event"))
        .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
}

fn sysfs_device_name(path: &Path) -> Option<String> {
    let node = path.file_name()?.to_str()?;
    let raw = fs::read_to_string(format!("/sys/class/input/{node}/device/name")).ok()?;
    Some(raw.trim().to_string())
}

fn is_device_gone(err: &io::Error) -> bool {
    matches!(err.raw_os_error(), Some(libc::ENODEV | libc::EIO))
}

pub struct GrabbedKeyboard {
    device: Device,
    fd_slot: Option<usize>,
    held_keys: KeyBitset,
    initial_leds: LockLedState,
}

impl GrabbedKeyboard {
    fn grab(mut device: Device, wait_for_release: bool) -> io::Result<Self> {
        if wait_for_release {
            wait_until_keys_released(&device, KEY_RELEASE_TIMEOUT);
        }
        let initial_leds = query_lock_leds(&device);
        device.grab()?;
        let held_keys = seed_held_keys(&device);
        let fd_slot = register_grabbed_fd(device.as_raw_fd());
        Ok(Self {
            device,
            fd_slot,
            held_keys,
            initial_leds,
        })
    }

    pub fn name(&self) -> &str {
        self.device.name().unwrap_or("<unnamed>")
    }
}

impl AsFd for GrabbedKeyboard {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.device.as_fd()
    }
}

impl AsRawFd for GrabbedKeyboard {
    fn as_raw_fd(&self) -> RawFd {
        self.device.as_raw_fd()
    }
}

impl Drop for GrabbedKeyboard {
    fn drop(&mut self) {
        let _ = self.device.ungrab();
        unregister_grabbed_fd(self.fd_slot.take(), self.device.as_raw_fd());
    }
}

pub struct DeviceManager {
    keyboards: HashMap<PathBuf, GrabbedKeyboard>,
    pointers: HashMap<PathBuf, Device>,
    ignored: HashSet<PathBuf>,
    inotify: Inotify,
}

impl DeviceManager {
    pub fn new() -> io::Result<Self> {
        let inotify = Inotify::init()?;
        inotify.watches().add(
            DEV_INPUT_DIR,
            WatchMask::CREATE | WatchMask::ATTRIB | WatchMask::DELETE | WatchMask::MOVED_TO,
        )?;

        let mut manager = Self {
            keyboards: HashMap::new(),
            pointers: HashMap::new(),
            ignored: HashSet::new(),
            inotify,
        };
        manager.rescan(true)?;
        Ok(manager)
    }

    fn rescan(&mut self, wait_for_release: bool) -> io::Result<()> {
        let mut present = HashSet::new();
        for entry in fs::read_dir(DEV_INPUT_DIR)? {
            let Ok(entry) = entry else {
                continue;
            };
            let path = entry.path();
            if is_event_device_node(&path) {
                present.insert(path);
            }
        }

        self.keyboards.retain(|path, _| present.contains(path));
        self.pointers.retain(|path, _| present.contains(path));
        self.ignored.retain(|path| present.contains(path));

        for path in present {
            let _ = self.probe_path(path, wait_for_release);
        }

        Ok(())
    }

    fn probe_path(&mut self, path: PathBuf, wait_for_release: bool) -> LockLedState {
        if self.keyboards.contains_key(&path)
            || self.pointers.contains_key(&path)
            || self.ignored.contains(&path)
        {
            return LockLedState::default();
        }
        if let Some(name) = sysfs_device_name(&path)
            && IGNORED_DEVICE_NAMES.contains(&name.as_str())
        {
            self.ignored.insert(path);
            return LockLedState::default();
        }
        let Ok(dev) = Device::open(&path) else {
            return LockLedState::default();
        };
        let caps = capabilities_from_evdev(&dev);
        match classify_device(&caps) {
            DeviceRole::GrabKeyboard => {
                if set_nonblocking(&dev).is_err() {
                    return LockLedState::default();
                }
                if let Ok(grabbed) = GrabbedKeyboard::grab(dev, wait_for_release) {
                    let initial_leds = grabbed.initial_leds;
                    self.keyboards.insert(path, grabbed);
                    return initial_leds;
                }
            }
            DeviceRole::WatchPointer => {
                if set_nonblocking(&dev).is_ok() {
                    self.pointers.insert(path, dev);
                }
            }
            DeviceRole::Ignore => {
                self.ignored.insert(path);
            }
        }
        LockLedState::default()
    }

    pub fn lock_led_state(&self) -> LockLedState {
        let mut combined = LockLedState::default();
        for kb in self.keyboards.values() {
            combined.merge(kb.initial_leds);
        }
        combined
    }

    pub fn caps_lock_state(&self) -> Option<bool> {
        self.lock_led_state().caps_lock
    }

    pub fn num_lock_state(&self) -> Option<bool> {
        self.lock_led_state().num_lock
    }

    fn remove_keyboard(&mut self, path: &Path, disconnected_keys: &mut Vec<u16>) {
        let Some(kb) = self.keyboards.remove(path) else {
            return;
        };
        if kb.held_keys.is_empty() {
            return;
        }
        let mut still_held = KeyBitset::new();
        for other in self.keyboards.values() {
            still_held.union_with(other.held_keys);
        }
        let mut to_release = kb.held_keys.difference(still_held);
        while let Some(code) = to_release.take_next() {
            disconnected_keys.push(code);
        }
    }

    pub fn ungrab_all(&mut self) {
        self.keyboards.clear();
        self.pointers.clear();
        self.ignored.clear();
    }

    pub fn inotify_fd(&self) -> BorrowedFd<'_> {
        self.inotify.as_fd()
    }

    pub fn keyboard_fds(&self) -> impl Iterator<Item = BorrowedFd<'_>> {
        self.keyboards.values().map(AsFd::as_fd)
    }

    pub fn pointer_fds(&self) -> impl Iterator<Item = BorrowedFd<'_>> {
        self.pointers.values().map(AsFd::as_fd)
    }

    pub fn keyboard_count(&self) -> usize {
        self.keyboards.len()
    }

    pub fn pointer_count(&self) -> usize {
        self.pointers.len()
    }

    pub fn keyboard_names(&self) -> Vec<String> {
        let mut names: Vec<_> = self
            .keyboards
            .values()
            .map(|kb| kb.name().to_string())
            .collect();
        names.sort();
        names
    }

    pub fn pointer_names(&self) -> Vec<String> {
        let mut names: Vec<_> = self
            .pointers
            .values()
            .map(|dev| dev.name().unwrap_or("<unnamed>").to_string())
            .collect();
        names.sort();
        names
    }

    pub fn drain_keyboard_events(
        &mut self,
        fd: RawFd,
        dead_hint: bool,
        out: &mut Vec<RawKeyEvent>,
        disconnected_keys: &mut Vec<u16>,
    ) {
        let mut remove_path: Option<PathBuf> = None;
        for (path, kb) in &mut self.keyboards {
            if kb.as_raw_fd() != fd {
                continue;
            }
            loop {
                match kb.device.fetch_events() {
                    Ok(events) => {
                        for ev in events {
                            if ev.event_type() == EventType::KEY {
                                let code = ev.code();
                                let value = ev.value();
                                kb.held_keys.record_key_event(code, value);
                                out.push(RawKeyEvent { code, value });
                            }
                        }
                    }
                    Err(err) if err.kind() == ErrorKind::WouldBlock => {
                        if dead_hint {
                            remove_path = Some(path.clone());
                        }
                        break;
                    }
                    Err(err) if is_device_gone(&err) || dead_hint => {
                        remove_path = Some(path.clone());
                        break;
                    }
                    Err(_) => break,
                }
            }
            break;
        }

        if let Some(path) = remove_path {
            self.remove_keyboard(&path, disconnected_keys);
        }
    }

    pub fn discard_stale_pointer_events(&mut self) {
        let mut dead_paths = Vec::new();
        for (path, dev) in &mut self.pointers {
            loop {
                match dev.fetch_events() {
                    Ok(events) => {
                        for _ in events {}
                    }
                    Err(err) if err.kind() == ErrorKind::WouldBlock => break,
                    Err(err) if is_device_gone(&err) => {
                        dead_paths.push(path.clone());
                        break;
                    }
                    Err(_) => break,
                }
            }
        }
        for path in dead_paths {
            self.pointers.remove(&path);
        }
    }

    pub fn drain_pointer_flushes(&mut self, fd: RawFd, dead_hint: bool) -> usize {
        let mut flushes = 0usize;
        let mut remove_path: Option<PathBuf> = None;
        for (path, dev) in &mut self.pointers {
            if dev.as_raw_fd() != fd {
                continue;
            }
            loop {
                match dev.fetch_events() {
                    Ok(events) => {
                        for ev in events {
                            if is_pointer_flush_event(ev.event_type().0, ev.code(), ev.value()) {
                                flushes += 1;
                            }
                        }
                    }
                    Err(err) if err.kind() == ErrorKind::WouldBlock => {
                        if dead_hint {
                            remove_path = Some(path.clone());
                        }
                        break;
                    }
                    Err(err) if is_device_gone(&err) || dead_hint => {
                        remove_path = Some(path.clone());
                        break;
                    }
                    Err(_) => break,
                }
            }
            break;
        }

        if let Some(path) = remove_path {
            self.pointers.remove(&path);
        }
        flushes
    }

    pub fn drain_hotplug(
        &mut self,
        disconnected_keys: &mut Vec<u16>,
    ) -> io::Result<LockLedState> {
        let mut buf = [0u8; 4096];
        let mut deleted = Vec::new();
        let mut touched = Vec::new();
        loop {
            match self.inotify.read_events(&mut buf) {
                Ok(events) => {
                    for event in events {
                        let Some(name) = event.name else {
                            continue;
                        };
                        let path = Path::new(DEV_INPUT_DIR).join(name);
                        if !is_event_device_node(&path) {
                            continue;
                        }
                        if event.mask.contains(EventMask::DELETE) {
                            deleted.push(path);
                        } else if event.mask.intersects(
                            EventMask::CREATE | EventMask::ATTRIB | EventMask::MOVED_TO,
                        ) {
                            touched.push(path);
                        }
                    }
                }
                Err(err) if err.kind() == ErrorKind::WouldBlock => break,
                Err(err) => return Err(err),
            }
        }
        for path in deleted {
            self.remove_keyboard(&path, disconnected_keys);
            self.pointers.remove(&path);
            self.ignored.remove(&path);
        }
        let mut new_leds = LockLedState::default();
        for path in touched {
            new_leds.merge(self.probe_path(path, false));
        }
        Ok(new_leds)
    }
}

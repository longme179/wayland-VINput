use std::fmt::Write as FmtWrite;
use std::os::fd::AsFd;
use std::process;
use std::time::Instant;

use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, delegate_noop};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};

use super::keymap::{ASCII_KEYS, XKB_KEYCODE_OFFSET, write_keymap_memfd};
use super::virtual_kb::InjectorError;

const fn build_unicode_evdev_slots() -> [u16; ASCII_KEYS.len()] {
    let mut slots = [0u16; ASCII_KEYS.len()];
    let mut i = 0;
    while i < ASCII_KEYS.len() {
        slots[i] = ASCII_KEYS[i].evdev_code;
        i += 1;
    }
    slots
}

pub const UNICODE_EVDEV_SLOTS: [u16; ASCII_KEYS.len()] = build_unicode_evdev_slots();
pub const MAX_UNICODE_SLOTS: usize = UNICODE_EVDEV_SLOTS.len();

const KEYMAP_FORMAT_XKB_V1: u32 = 1;
const KEY_STATE_RELEASED: u32 = 0;
const KEY_STATE_PRESSED: u32 = 1;

pub fn unicode_keysym(ch: char) -> String {
    let cp = ch as u32;
    if cp <= 0xFFFF {
        format!("U{cp:04X}")
    } else {
        format!("U{cp:06X}")
    }
}

pub fn build_unicode_keymap(unique_chars: &[char], group_name: &str) -> String {
    let count = unique_chars.len().min(MAX_UNICODE_SLOTS);
    let safe_name: String = group_name
        .chars()
        .map(|ch| match ch {
            '"' | '\\' | '\n' | '\r' | '\0' => '_',
            other => other,
        })
        .collect();

    let mut out = String::with_capacity(512 + count * 64);
    out.push_str("xkb_keymap {\n");

    out.push_str("xkb_keycodes \"(unnamed)\" {\n");
    out.push_str("    minimum = 8;\n");
    out.push_str("    maximum = 255;\n");
    for (slot, &evdev_code) in UNICODE_EVDEV_SLOTS.iter().take(count).enumerate() {
        let _ = writeln!(
            out,
            "    <U{slot:03}> = {};",
            evdev_code + XKB_KEYCODE_OFFSET
        );
    }
    out.push_str("};\n");

    out.push_str("xkb_types \"(unnamed)\" {\n");
    out.push_str("    include \"complete\"\n");
    out.push_str("};\n");

    out.push_str("xkb_compatibility \"(unnamed)\" {\n");
    out.push_str("    include \"complete\"\n");
    out.push_str("};\n");

    out.push_str("xkb_symbols \"(unnamed)\" {\n");
    let _ = writeln!(out, "    name[Group1]=\"{safe_name}\";");
    for (slot, &ch) in unique_chars.iter().take(count).enumerate() {
        let sym = unicode_keysym(ch);
        let _ = writeln!(out, "    key <U{slot:03}> {{ symbols[Group1] = [ {sym} ] }};");
    }
    out.push_str("};\n");

    out.push_str("};\n");
    out
}

pub fn plan_unicode_chunks(text: &str) -> Vec<(Vec<char>, Vec<u16>)> {
    let mut chunks = Vec::new();
    let mut unique_chars: Vec<char> = Vec::new();
    let mut evdev_codes: Vec<u16> = Vec::new();

    for ch in text.chars() {
        if let Some(slot) = unique_chars.iter().position(|&existing| existing == ch) {
            evdev_codes.push(UNICODE_EVDEV_SLOTS[slot]);
            continue;
        }
        if unique_chars.len() >= MAX_UNICODE_SLOTS {
            chunks.push((
                std::mem::take(&mut unique_chars),
                std::mem::take(&mut evdev_codes),
            ));
        }
        let slot = unique_chars.len();
        unique_chars.push(ch);
        evdev_codes.push(UNICODE_EVDEV_SLOTS[slot]);
    }

    if !unique_chars.is_empty() {
        chunks.push((unique_chars, evdev_codes));
    }

    chunks
}

#[derive(Default)]
struct UnicodeAppState {
    seat: Option<wl_seat::WlSeat>,
    vk_manager: Option<ZwpVirtualKeyboardManagerV1>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for UnicodeAppState {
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

delegate_noop!(UnicodeAppState: ignore wl_seat::WlSeat);
delegate_noop!(UnicodeAppState: ignore ZwpVirtualKeyboardManagerV1);
delegate_noop!(UnicodeAppState: ignore ZwpVirtualKeyboardV1);

pub struct UnicodeVirtualKeyboard {
    conn: Connection,
    event_queue: EventQueue<UnicodeAppState>,
    state: UnicodeAppState,
    vk: ZwpVirtualKeyboardV1,
    pid: u32,
    keymap_seq: u64,
    start_time: Instant,
}

impl UnicodeVirtualKeyboard {
    pub fn connect() -> Result<Self, InjectorError> {
        let conn = Connection::connect_to_env().map_err(InjectorError::WaylandConnect)?;
        let mut event_queue = conn.new_event_queue::<UnicodeAppState>();
        let qh = event_queue.handle();
        let _registry = conn.display().get_registry(&qh, ());

        let mut state = UnicodeAppState::default();
        event_queue
            .roundtrip(&mut state)
            .map_err(InjectorError::WaylandDispatch)?;

        let seat = state.seat.clone().ok_or(InjectorError::MissingSeat)?;
        let vk_manager = state
            .vk_manager
            .clone()
            .ok_or(InjectorError::MissingVirtualKeyboardManager)?;

        let vk = vk_manager.create_virtual_keyboard(&seat, &qh, ());
        event_queue
            .roundtrip(&mut state)
            .map_err(InjectorError::WaylandDispatch)?;

        Ok(Self {
            conn,
            event_queue,
            state,
            vk,
            pid: process::id(),
            keymap_seq: 0,
            start_time: Instant::now(),
        })
    }

    pub fn emit_text(&mut self, text: &str) -> Result<(), InjectorError> {
        let chunks = plan_unicode_chunks(text);
        if chunks.is_empty() {
            return Ok(());
        }

        let chunk_count = chunks.len();
        for (idx, (unique_chars, evdev_codes)) in chunks.into_iter().enumerate() {
            self.keymap_seq = self.keymap_seq.wrapping_add(1);
            let group_name = format!("VINput-Unicode-{}-{}", self.pid, self.keymap_seq);
            let keymap = build_unicode_keymap(&unique_chars, &group_name);
            let (fd, size) = write_keymap_memfd(&keymap).map_err(InjectorError::KeymapMemfd)?;
            self.vk.keymap(KEYMAP_FORMAT_XKB_V1, fd.as_fd(), size);
            self.vk.modifiers(0, 0, 0, 0);
            for evdev_code in evdev_codes {
                self.tap_key(evdev_code);
            }
            self.conn.flush().map_err(InjectorError::WaylandFlush)?;
            if chunk_count > 1 && idx + 1 < chunk_count {
                self.roundtrip()?;
            }
        }

        Ok(())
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

    fn tap_key(&self, evdev_code: u16) {
        let time = self.timestamp_ms();
        let code = u32::from(evdev_code);
        self.vk.key(time, code, KEY_STATE_PRESSED);
        self.vk.key(time, code, KEY_STATE_RELEASED);
    }
}

impl Drop for UnicodeVirtualKeyboard {
    fn drop(&mut self) {
        self.vk.destroy();
        let _ = self.conn.flush();
    }
}

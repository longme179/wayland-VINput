use std::ffi::{CStr, CString, c_char, c_int};
use std::ptr::NonNull;

use wayland_im_vtech::injector::keymap::{
    EVDEV_BACKSPACE, EVDEV_ENTER, EVDEV_ESC, EVDEV_LEFT, EVDEV_RIGHT, EVDEV_TAB, LevelShift,
    VI_ENTRIES, XKB_KEYCODE_OFFSET, build_xkb_keymap, lookup_char,
};
use wayland_im_vtech::types::ModifierMask;

#[repr(C)]
struct XkbContext {
    _private: [u8; 0],
}

#[repr(C)]
struct XkbKeymap {
    _private: [u8; 0],
}

#[repr(C)]
struct XkbState {
    _private: [u8; 0],
}

const XKB_CONTEXT_NO_FLAGS: c_int = 0;
const XKB_KEYMAP_FORMAT_TEXT_V1: c_int = 1;
const XKB_KEYMAP_COMPILE_NO_FLAGS: c_int = 0;
const XKB_MOD_INVALID: u32 = 0xffff_ffff;

#[link(name = "xkbcommon")]
unsafe extern "C" {
    fn xkb_context_new(flags: c_int) -> *mut XkbContext;
    fn xkb_context_unref(context: *mut XkbContext);
    fn xkb_keymap_new_from_string(
        context: *mut XkbContext,
        string: *const c_char,
        format: c_int,
        flags: c_int,
    ) -> *mut XkbKeymap;
    fn xkb_keymap_unref(keymap: *mut XkbKeymap);
    fn xkb_keymap_mod_get_index(keymap: *mut XkbKeymap, name: *const c_char) -> u32;
    fn xkb_state_new(keymap: *mut XkbKeymap) -> *mut XkbState;
    fn xkb_state_unref(state: *mut XkbState);
    fn xkb_state_update_mask(
        state: *mut XkbState,
        depressed_mods: u32,
        latched_mods: u32,
        locked_mods: u32,
        depressed_layout: u32,
        latched_layout: u32,
        locked_layout: u32,
    ) -> u32;
    fn xkb_state_key_get_utf32(state: *mut XkbState, key: u32) -> u32;
    fn xkb_state_key_get_one_sym(state: *mut XkbState, key: u32) -> u32;
}

struct XkbCtxHandle(NonNull<XkbContext>);
struct XkbKeymapHandle(NonNull<XkbKeymap>);
struct XkbStateHandle(NonNull<XkbState>);

impl Drop for XkbCtxHandle {
    fn drop(&mut self) {
        unsafe { xkb_context_unref(self.0.as_ptr()) };
    }
}

impl Drop for XkbKeymapHandle {
    fn drop(&mut self) {
        unsafe { xkb_keymap_unref(self.0.as_ptr()) };
    }
}

impl Drop for XkbStateHandle {
    fn drop(&mut self) {
        unsafe { xkb_state_unref(self.0.as_ptr()) };
    }
}

struct XkbHarness {
    state: XkbStateHandle,
    keymap: XkbKeymapHandle,
    _ctx: XkbCtxHandle,
}

impl XkbHarness {
    fn from_keymap(keymap_str: &str) -> Self {
        let c_keymap = CString::new(keymap_str).expect("keymap contains interior NUL");
        let ctx = XkbCtxHandle(
            NonNull::new(unsafe { xkb_context_new(XKB_CONTEXT_NO_FLAGS) })
                .expect("xkb_context_new returned null"),
        );
        let keymap = XkbKeymapHandle(
            NonNull::new(unsafe {
                xkb_keymap_new_from_string(
                    ctx.0.as_ptr(),
                    c_keymap.as_ptr(),
                    XKB_KEYMAP_FORMAT_TEXT_V1,
                    XKB_KEYMAP_COMPILE_NO_FLAGS,
                )
            })
            .expect("libxkbcommon failed to compile generated keymap"),
        );
        let state = XkbStateHandle(
            NonNull::new(unsafe { xkb_state_new(keymap.0.as_ptr()) })
                .expect("xkb_state_new returned null"),
        );

        Self {
            state,
            keymap,
            _ctx: ctx,
        }
    }

    fn mod_index(&self, name: &CStr) -> u32 {
        unsafe { xkb_keymap_mod_get_index(self.keymap.0.as_ptr(), name.as_ptr()) }
    }

    fn set_mods(&mut self, mods: u32) {
        unsafe {
            xkb_state_update_mask(self.state.0.as_ptr(), mods, 0, 0, 0, 0, 0);
        }
    }

    fn resolve_utf32(&mut self, evdev_code: u16, shifted: bool, level_shift: LevelShift) -> u32 {
        let mut mods = level_shift.xkb_mod_mask();
        if shifted {
            mods |= ModifierMask::SHIFT.xkb_mods_depressed();
        }
        self.set_mods(mods);
        let xkb_code = u32::from(evdev_code + XKB_KEYCODE_OFFSET);
        unsafe { xkb_state_key_get_utf32(self.state.0.as_ptr(), xkb_code) }
    }

    fn resolve_sym(&mut self, evdev_code: u16) -> u32 {
        self.set_mods(0);
        let xkb_code = u32::from(evdev_code + XKB_KEYCODE_OFFSET);
        unsafe { xkb_state_key_get_one_sym(self.state.0.as_ptr(), xkb_code) }
    }
}

#[test]
fn libxkbcommon_compiles_keymap_and_resolves_all_characters() {
    let mut harness = XkbHarness::from_keymap(&build_xkb_keymap());

    let shift_idx = harness.mod_index(c"Shift");
    assert_ne!(shift_idx, XKB_MOD_INVALID);
    assert_eq!(1u32 << shift_idx, ModifierMask::SHIFT.xkb_mods_depressed());

    let ctrl_idx = harness.mod_index(c"Control");
    assert_eq!(1u32 << ctrl_idx, ModifierMask::CTRL.xkb_mods_depressed());

    let mod1_idx = harness.mod_index(c"Mod1");
    assert_eq!(1u32 << mod1_idx, ModifierMask::ALT.xkb_mods_depressed());

    let mod4_idx = harness.mod_index(c"Mod4");
    assert_eq!(1u32 << mod4_idx, ModifierMask::SUPER.xkb_mods_depressed());

    let mod3_idx = harness.mod_index(c"Mod3");
    assert_eq!(1u32 << mod3_idx, LevelShift::Level5.xkb_mod_mask());

    let mod5_idx = harness.mod_index(c"Mod5");
    assert_eq!(1u32 << mod5_idx, LevelShift::Level3.xkb_mod_mask());

    for entry in &VI_ENTRIES {
        let lower_cp = harness.resolve_utf32(entry.evdev_code, false, entry.level_shift);
        assert_eq!(
            lower_cp, entry.lower as u32,
            "evdev {} {:?} unshifted resolved to U+{lower_cp:04X}, expected '{}' (U+{:04X})",
            entry.evdev_code, entry.level_shift, entry.lower, entry.lower as u32
        );

        let upper_cp = harness.resolve_utf32(entry.evdev_code, true, entry.level_shift);
        assert_eq!(
            upper_cp, entry.upper as u32,
            "evdev {} {:?} shifted resolved to U+{upper_cp:04X}, expected '{}' (U+{:04X})",
            entry.evdev_code, entry.level_shift, entry.upper, entry.upper as u32
        );
    }

    for byte in 0x20u8..=0x7Eu8 {
        let ch = char::from(byte);
        let spec = lookup_char(ch).expect("ASCII printable char missing");
        let resolved = harness.resolve_utf32(spec.evdev_code, spec.needs_shift, spec.level_shift);
        assert_eq!(
            resolved, ch as u32,
            "ASCII '{ch}' resolved to U+{resolved:04X} via evdev {} shift={} {:?}",
            spec.evdev_code, spec.needs_shift, spec.level_shift
        );
    }

    assert_eq!(harness.resolve_sym(EVDEV_ESC), 0xff1b);
    assert_eq!(harness.resolve_sym(EVDEV_BACKSPACE), 0xff08);
    assert_eq!(harness.resolve_sym(EVDEV_TAB), 0xff09);
    assert_eq!(harness.resolve_sym(EVDEV_ENTER), 0xff0d);
    assert_eq!(harness.resolve_sym(EVDEV_LEFT), 0xff51);
    assert_eq!(harness.resolve_sym(EVDEV_RIGHT), 0xff53);
}

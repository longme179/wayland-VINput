# VINput design system

This document defines the visual specification for the VINput Settings application (`gui/wayland_vinput_gui.py`), the floating candidate popup (`gui/wayland_vinput_candidates.py`), and their shared stylesheet (`gui/style.css`), adapted from `VoltAgent/awesome-design-md` (`design-md/apple/DESIGN.md`) for GTK4 and libadwaita 1.9 on Wayland.

## Visual theme and atmosphere

VINput follows the quiet, tactile clarity of macOS System Settings. Window chrome recedes behind the controls. Hierarchy comes from calibrated neutral background steps, 1px hairline borders, and disciplined typography rather than decorative gradients or drop shadows.

## Color palette and roles

The interface obeys the single chromatic accent law. All interactive active states, focus rings, checked switches, and primary actions use one Apple blue family. No second decorative accent competes with it.

### Light theme (`window.vinput-window.vinput-light`)

| Role | Token value | Usage |
| :--- | :--- | :--- |
| Canvas | `#f5f5f7` | Main content pane and content header bar |
| Sidebar | `#ededf0` | Navigation split pane and sidebar header bar |
| Inset card | `#ffffff` | Grouped preference lists, composer cards, active segmented buttons |
| Hover fill | `#f0f0f3` | Row hover and secondary button hover |
| Subtle fill | `rgba(0, 0, 0, 0.05)` | Segmented tracks, keycap fill, macro trigger tags, recessed frames |
| Hairline | `rgba(0, 0, 0, 0.08)` | Card borders, sidebar divider, keycap borders, text frame borders |
| Primary ink | `#1d1d1f` | Headings, row titles, primary controls, active text |
| Secondary ink | `#6e6e73` | Subtitles, section captions, inactive segmented labels, metadata |
| Action blue | `#0071e3` | Solid primary buttons, active `VI` segment, checked switches, selected sidebar icon |
| Action blue hover | `#0077ed` | Solid primary button hover and active `VI` hover |
| Link accent | `#0066cc` | Inline accent labels and active focus indicator on light backgrounds |

### Dark theme (`window.vinput-window.vinput-dark`)

| Role | Token value | Usage |
| :--- | :--- | :--- |
| Canvas | `#1c1c1e` | Main content pane and content header bar |
| Sidebar | `#222224` | Navigation split pane and sidebar header bar |
| Inset card | `#272729` | Grouped preference lists and inset cards |
| Elevated layer | `#2c2c2e` | Secondary button backgrounds, keycaps, popover items |
| Active neutral segment | `#3a3a3c` | Active `EN` segment, active App Profiles tab segment, and active Appearance segment |
| Hover fill | `#323236` | Row hover and secondary button hover |
| Subtle fill | `rgba(255, 255, 255, 0.06)` | Header and tab segmented tracks, macro trigger tags |
| Inset track | `#1c1c1e` | Recessed Appearance segmented track (`--vinput-inset-track`) and sandbox trace frame inside `#272729` cards |
| Hairline | `rgba(255, 255, 255, 0.09)` | Card borders, sidebar divider, keycap borders, input borders |
| Primary ink | `#f5f5f7` | Headings, row titles, primary controls, active text |
| Secondary ink | `#98989d` | Subtitles, captions, inactive segmented labels, metadata |
| Sky accent | `#2997ff` | Selected sidebar icons, accent text, checked switches (hover `#40a3ff`), focus rings on dark backgrounds |
| Solid accent button | `#0071e3` | Primary buttons and active `VI` segment with `#ffffff` ink (hover `#0077ed`) |

`gui/style.css` declares all light and dark values as `--vinput-*` custom properties on `window.vinput-window.vinput-light` and `window.vinput-window.vinput-dark` so component rules share one declaration without duplicating theme blocks.

### Status cues

- Connection indicator dot is 7px in diameter (`#248a3d` in light mode, `#30d158` in dark mode when the daemon is running; `#8e8e93` when offline).
- Conflict and validation advisories use muted amber ink (`#b25000` in light mode, `#ffd60a` in dark mode) with no saturated alert box.

## Typography rules

- UI font stack: `"Inter Display", "Inter", sans-serif`.
- Monospace font stack: `"JetBrainsMono Nerd Font", "Adwaita Mono", monospace`, reserved for keycaps, focused `app_id` labels, app pattern rows, macro triggers, and Telex simulator traces.
- Strict weight ladder: `400` for body copy and subtitles, `600` for section titles, active tabs, row emphasis, and buttons, and `700` for the sidebar wordmark and keycap labels. Weight `500` is prohibited across `gui/style.css`.
- Headings use `-0.25px` letter spacing. Multi-line body text and subtitles keep readable vertical rhythm and avoid cramped padding.

## Geometry and depth

Every corner radius comes from a 4-step grammar:

- `6px`: Primary and secondary buttons, shortcut recorder buttons, keycaps, active segmented control items, macro trigger tags, and health status tags.
- `8px`: Sidebar navigation rows, segmented control outer tracks, text editor and trace frames, and window picker popover rows.
- `12px`: Inset macOS preference cards (`list.boxed-list`, `.vinput-inset-card`, and `popover.background > contents`).
- `999px`: Strictly search entries (`entry.vinput-search-entry`), switch tracks and sliders, and the 7px connection dot.

Depth rules:

- Zero `linear-gradient` or `radial-gradient` declarations in `gui/style.css` or `packaging/wayland-vinput.svg`.
- Zero decorative `box-shadow` declarations. Only `box-shadow: none;` is allowed to remove default GTK chrome shadows.
- Separate adjacent regions with background tone steps and 1px hairline borders.

## Layout and component grammar

### Window frame and chrome

- Default window size is `820x560` with a minimum size of `660x460`.
- `Adw.NavigationSplitView` constrains the sidebar to `204px` minimum, `228px` maximum, and `0.25` width fraction.
- The sidebar opens with a quiet `VINput` wordmark and `Wayland Telex` caption, lists 4 navigation items (`General`, `App Profiles`, `Macros`, `Sandbox`), and ends with a plain daemon status row (7px dot plus `Running` or `Offline` text, with no pill border).
- The content `Adw.HeaderBar` shows the current page title (`14px`, weight `600`) and packs a compact adaptive segmented switcher (`8px` track, `6px` segments) next to an icon-only `Reload Config` button (`view-refresh-symbolic`). When only `vi-telex` is enabled, it renders `VI | EN`; when multiple engines are enabled, it appends one segment per enabled engine badge (`VI | ZH | EN`).

### Pages

1. **General**: Opens with a single-row **Current Focus** inset card displaying the focused `app_id` in monospace, profile label, and active mode (`Vietnamese (Telex)`, `Chinese (Pinyin)`, `English`, or `Daemon Offline`). Next comes the **Shortcuts** inset group containing the interactive **Toggle Vietnamese / English** (or **Cycle Input Language** when multiple engines are enabled) row (flat `6px` keycaps, **Record...** button that acquires a daemon capture lease and switches to **Cancel**, and **Presets** menu button with checkmarked presets), an inline muted advisory row shown only on Niri bind conflicts or invalid key presses, and a static **Emergency Ungrab** row (`Ctrl + Alt + Shift + Esc`). Below it sits the **Input Languages** inset group (`Adw.SwitchRow` per registered engine, preventing the last remaining engine from being disabled), followed by the **Typing Behavior** inset group (**Strict Telex Undo**, **Default Profile**, **Browser-Safe Strategy**) and the **Appearance** inset group with a single **Theme** row holding a 3-way segmented control (**System** | **Light** | **Dark**, `8px` track, `6px` active segment) persisted atomically in `gui.json` beside `config.toml`.
2. **App Profiles**: Opens with a 3-tab segmented control (**Auto-English**, **Browser-Safe**, **Standard VI**) showing live counts. One toolbar row pairs a `999px` search entry with a `6px` **Pick Window** menu button listing open Niri windows. Below sits one inset card for the selected tab containing a 1-line explanation, an inline add bar, and dense `36px` monospace pattern rows with flat remove buttons.
3. **Macros**: Opens with an inset composer card holding one horizontal input row (**Trigger**, arrow, **Replacement**, primary **Add** button) and a plain muted case-preview caption beneath it. Below sits a search bar and a 2-column inset list with uniform-width `6px` monospace trigger tags aligned via `Gtk.SizeGroup`, replacement text, and flat remove buttons.
4. **Sandbox**: Stacks a **Live Typing Area** inset card (1px bordered text view with placeholder and secondary **Clear** button), a **Telex Engine Trace** inset card (input entry, primary **Simulate** button, recessed monospace output frame expanding naturally up to `200px`), a **System Health** inset group (**Active Hotkey**, **Daemon Service**, **Tray Service**, **Candidate Popup**, **IPC Socket**, **Config File**), and a footer row of secondary `6px` buttons (**Open Config**, **Copy Diagnostics**, **Restart Daemon**).

### Floating candidate popup (`gui/wayland_vinput_candidates.py`)

- Runs as an independent GTK4 `Gtk4LayerShell` overlay (`Layer.OVERLAY`, `KeyboardMode.NONE`, bottom-anchored with `48px` margin, exclusive zone `0`) so it never steals keyboard focus.
- Uses a transparent toplevel (`window.vinput-window.vinput-candidate-window`) wrapping a single `.vinput-candidate-card` (`12px` radius, `1px solid var(--vinput-hairline)`, `--vinput-card` surface, `padding: 10px 12px`, no shadow).
- Header row pairs a `6px` monospace engine badge (`.vinput-cand-badge`, `11px`, weight `700`, `--vinput-accent-tint` / `--vinput-accent-text`), monospace preedit text (`.vinput-cand-preedit`, `13px`, weight `600`), and right-aligned page counter (`.vinput-cand-page`, `11px`, weight `600`, `--vinput-ink-secondary`).
- Candidate strip renders up to 9 flat clickable `6px` buttons (`.vinput-cand-item`) holding monospace index (`11px`, weight `700`) and candidate text (`15px`, weight `400`, `use_markup=False`). The selected item uses `--vinput-accent-solid` (`#0071e3`) with `#ffffff` ink at weight `600`.
- Syncs theme live from `gui.json` via `Gio.FileMonitor` and `Adw.StyleManager`, and hides (`set_visible(False)`) whenever no candidate state is active.

### Caret-anchored mode indicator pill (`src/caret_popup.rs`)

- Rendered by `wayland-vinput tray` for `1.1s` whenever the active language changes on the focused window, hiding immediately on window switch or when a candidate popup opens.
- Sized at `46x26` logical px (`8px` corner radius) and rasterized at `2x` HiDPI (`92x52` physical px) into pre-allocated premultiplied `ARGB8888` `wl_shm` buffers with an empty Wayland input region (100% click-through).
- Uses solid `#0071E3` fill for `VI` and `ZH`, solid `#48484A` Graphite fill for `EN`, a subtle `1px` inner highlight rim, and centered white SDF vector glyphs shared with the tray badge.
- Anchors beside the live text cursor via `zwp_input_method_v2::get_input_popup_surface` (with no keyboard grab) whenever a `text-input-v3` surface is active, and falls back to a bottom-center `zwlr_layer_shell_v1` overlay (`Layer::Overlay`, `KeyboardInteractivity::None`, `48px` bottom margin, exclusive zone `0`) in terminals or XWayland apps.

### App icon

`packaging/wayland-vinput.svg` uses a flat solid `#0071E3` squircle (`rx="28"`), a subtle inner `#FFFFFF` stroke at `0.18` opacity, and a centered white `VI` wordmark with no gradient definitions.

## Anti-generic-AI do and don't checklist

### Do

- Apply the saved theme preference (`system`, `light`, or `dark`) from `gui.json` to `Adw.StyleManager` on startup, and sync `.vinput-light` and `.vinput-dark` from `Adw.StyleManager.get_default().get_dark()` on startup and `notify::dark`.
- Keep all interactive labels plain text (`use_markup=False`) so user-entered `app_id` patterns and macro strings containing `&` or `<` never break Pango rendering.
- Keep preference lists dense and scannable, with one active profile list visible at a time on **App Profiles**.
- Use flat `6px` radius buttons, keycaps, and tags everywhere outside search bars and switches.

### Don't

- Do not add a large Hero banner card or gradient emblem to the **General** page.
- Do not apply `border-radius: 999px` to regular buttons, macro triggers, or status badges.
- Do not introduce a second chromatic accent color alongside Apple blue.
- Do not use `font-weight: 500`, decorative `box-shadow`, or `linear-gradient` / `radial-gradient`.
- Do not stack all three App Profile lists vertically in one long scrolling column.

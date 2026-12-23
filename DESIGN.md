# VINput design system

This document defines the visual specification for the VINput Settings application (`gui/wayland_vinput_gui.py`), the unified native Wayland overlay (`src/overlay/` inside `wayland-vinput tray`), the optional standalone fallback popup (`gui/wayland_vinput_candidates.py`), and the shared stylesheet (`gui/style.css`), adapted from `VoltAgent/awesome-design-md` (`design-md/apple/DESIGN.md`) for GTK4 and libadwaita 1.9 on Wayland.

## Visual theme and atmosphere

VINput follows the quiet, tactile clarity of macOS System Settings. Window chrome recedes behind the controls. Hierarchy comes from calibrated neutral background steps, 1px hairline borders, and disciplined typography rather than decorative gradients or drop shadows.

## Color palette and roles

Interactive chrome obeys the single Apple blue accent law. Focus rings (`:focus-visible` using `--vinput-accent`), checked switches, selected sidebar icons, primary buttons, and `VI` language states use Apple blue. One semantic secondary color, Apple crimson (`#c9342b`), is reserved exclusively for `ZH` (`zh-pinyin`) language identity across the tray badge, mode pill, candidate badge, HeaderBar `ZH` segment (`.active-zh`), and Current Focus mode label (`.mode-zh`).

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
| Action blue | `#0071e3` | Solid primary buttons, active `VI` segment, checked switches, `:focus-visible` ring, selected sidebar icon |
| Action blue hover | `#0077ed` | Solid primary button hover and active `VI` hover |
| Link accent | `#0066cc` | Inline accent labels and active `VI` focus indicator on light backgrounds |
| Semantic ZH solid | `#c9342b` | Active `ZH` HeaderBar segment (`.active-zh`, hover `#dc3e35`), tray icon, and mode pill |
| Semantic ZH ink | `#b52a22` | Inline `ZH` focus label (`.mode-zh`) and candidate card `ZH` badge text on `rgba(201, 52, 43, 0.12)` tint |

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
| Inset track | `#1c1c1e` | Recessed Appearance and Sandbox segmented tracks (`--vinput-inset-track`) and trace frames inside `#272729` cards |
| Hairline | `rgba(255, 255, 255, 0.09)` | Card borders, sidebar divider, keycap borders, input borders |
| Primary ink | `#f5f5f7` | Headings, row titles, primary controls, active text |
| Secondary ink | `#98989d` | Subtitles, captions, inactive segmented labels, metadata |
| Sky accent | `#2997ff` | Selected sidebar icons, accent text, checked switches (hover `#40a3ff`), `:focus-visible` rings on dark backgrounds |
| Solid accent button | `#0071e3` | Primary buttons and active `VI` segment with `#ffffff` ink (hover `#0077ed`) |
| Semantic ZH solid | `#c9342b` | Active `ZH` HeaderBar segment (`.active-zh`, hover `#dc3e35`), tray icon, and mode pill |
| Semantic ZH ink | `#ff6961` / `#ff7d75` | Inline `ZH` focus label (`.mode-zh`, `#ff6961`) and candidate card `ZH` badge ink (`#ff7d75`) on `rgba(255, 105, 97, 0.14)` tint |

`gui/style.css` declares all light and dark values as `--vinput-*` custom properties on `window.vinput-window.vinput-light` and `window.vinput-window.vinput-dark` so component rules share one declaration without duplicating theme blocks.

### Focus rings and status cues

- Keyboard focus rings (`:focus-visible`) use `2px solid var(--vinput-accent)` (`#0071e3` light, `#2997ff` dark) instead of the GNOME default `#3584e4`. Text inputs (`entry:focus-within`) set `outline: none;` and highlight their `1px` border with `--vinput-accent` so inputs never display double focus rings.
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

- Zero `linear-gradient` or `radial-gradient` declarations in `gui/style.css`. UI surfaces stay flat while `packaging/wayland-vinput.svg` renders the standalone 3D keycap app icon.
- Zero decorative `box-shadow` declarations. Only `box-shadow: none;` is allowed to remove default GTK chrome shadows.
- Separate adjacent regions with background tone steps and 1px hairline borders.

## Layout and component grammar

### Window frame and chrome

- Default window size is `820x560` with a minimum size of `660x460`.
- `Adw.NavigationSplitView` constrains the sidebar to `204px` minimum, `228px` maximum, and `0.25` width fraction.
- The sidebar opens with the 28px `wayland-vinput` keycap logo beside a quiet `VINput` wordmark and `Wayland Input` caption, lists 4 navigation items (`General`, `App Profiles`, `Macros`, `Sandbox`), and ends with a plain daemon status row (7px dot plus `Running` or `Offline` text, with no pill border).
- The content `Adw.HeaderBar` shows the current page title (`14px`, weight `600`) and packs a compact adaptive segmented switcher (`8px` track, `6px` segments) next to an icon-only `Reload Config` button (`view-refresh-symbolic`). When only `vi-telex` is enabled, it renders `VI | EN`; when multiple engines are enabled, it appends one segment per enabled engine badge (`VI | ZH | EN`) in configured cycle order. Active `VI` uses `.active-vi` (`#0071e3`), active `ZH` uses `.active-zh` (`#c9342b`), and active `EN` uses `.active-en`.

### Pages

1. **General**: Opens with a single-row **Current Focus** inset card displaying the focused `app_id` in monospace, profile label, and active mode (`Vietnamese (Telex)` in `.mode-vi`, `Chinese (Pinyin)` in `.mode-zh`, `English` in `.mode-en`, or `Daemon Offline` in `.mode-off`). Next comes the **Shortcuts** inset group containing the interactive **Toggle Vietnamese / English** (or **Cycle Input Language** when multiple engines are enabled) row (flat `6px` keycaps, **Record...** button that acquires a daemon capture lease and switches to **Cancel**, and **Presets** menu button with checkmarked presets), an inline muted advisory row shown only on Niri bind conflicts or invalid key presses, and a static **Emergency Ungrab** row (`Ctrl + Alt + Shift + Esc`). Below it sits the **Input Languages** inset group (`Adw.SwitchRow` per registered engine, preserving custom cycle order and preventing the last remaining engine from being disabled), followed by the **Typing Behavior** inset group (**Strict Telex Undo**, **Default Profile**, **Browser-Safe Strategy**) and the **Appearance** inset group with a single **Theme** row holding a 3-way segmented control (**System** | **Light** | **Dark**, `8px` track, `6px` active segment) persisted atomically in `gui.json` beside `config.toml`.
2. **App Profiles**: Opens with a 3-tab segmented control (**Auto-English**, **Browser-Safe**, **Standard VI**) showing live counts. One toolbar row pairs a `999px` search entry with a `6px` **Pick Window** menu button listing open Niri windows (hiding `io.github.longme179.WaylandVinput` and highlighting each window's matched profile button with `.matched-profile`). Below sits one inset card for the selected tab containing a 1-line explanation, an inline add bar with trailing-wildcard validation (rejecting mid-string `*`), and dense `36px` monospace pattern rows with flat remove buttons.
3. **Macros**: Opens with an inset composer card holding one horizontal input row (**Trigger (a-z)**, arrow, **Replacement**, primary **Add** / **Save** button), an inline amber validation hint rejecting non-ASCII or non-alphabetic triggers, and a muted case-preview caption matching Rust `MacroTable::expand` (single-character uppercase capitalizes only the first letter). Below sits a search bar and a 2-column inset list with uniform-width `6px` monospace lowercase trigger tags aligned via `Gtk.SizeGroup`, replacement text, and flat remove buttons.
4. **Sandbox**: Stacks a **Live Typing Area** inset card (1px bordered text view with placeholder and secondary **Clear** button), an **Engine Trace** inset card (a 2-way **VI Telex** | **ZH Pinyin** segmented switcher, input entry, primary **Simulate** button, and recessed monospace output frame expanding naturally up to `240px`), a **System Health** inset group (**Active Hotkey**, **Daemon Service**, **Tray & Overlay**, **IPC Socket**, **Config File**), and a footer row of secondary `6px` buttons (**Open Config**, **Copy Diagnostics**, **Restart Daemon**).

### Unified native Wayland overlay (`src/overlay/`)

Both the transient language mode pill and the Chinese Pinyin candidate popup render natively inside `wayland-vinput tray` (`wayland-vinput-tray.service`), eliminating any separate background Python candidate service.

- `src/overlay/mod.rs`: Owns the Wayland event queue (`zwp_input_method_v2`, `zwlr_layer_shell_v1`, `wp_viewporter`, `wl_pointer`), pointer hover and left-click hit-testing for candidate items, buffer lifecycle, and an `inotify` watcher that reloads `gui.json` live when you switch Light or Dark mode in Settings.
- `src/overlay/render.rs`: Rasterizes the `50x30` logical px (`46x26` inner pill, `8px` corner radius) mode pill at `2x` HiDPI (`100x60` physical px) into pre-allocated premultiplied `ARGB8888` `wl_shm` buffers, and renders the Pango/Cairo candidate card (up to `780px` wide, `12px` card radius, `1px` hairline border, `6px` engine badge and up to 9 clickable candidate pills).
- `src/overlay/pangocairo.rs`: Loads `libcairo.so.2`, `libpango-1.0.so.0`, `libpangocairo-1.0.so.0`, and `libgobject-2.0.so.0` lazily via `dlopen` on first candidate render, allocating zero graphics memory for Vietnamese-only users.
- **3-tier positioning architecture**:
  1. **Tier 1 (Native caret)**: Anchors directly beside the live text cursor via `zwp_input_method_v2::get_input_popup_surface` (with no keyboard grab) whenever a `text-input-v3` surface reports a valid caret rectangle (`width > 0 || height > 0`, `height <= 160px`, with a `150ms` deactivation grace window).
  2. **Tier 2 (Near-cursor pointer probe)**: On apps without `text-input-v3` (terminals, XWayland, Electron apps without IM support), maps a transient `1x1` transparent `wp_viewporter` probe surface to capture pointer coordinates and places a `zwlr_layer_shell_v1` overlay (`Layer::Overlay`, `Anchor::Top | Anchor::Left`, `KeyboardInteractivity::None`) near the pointer, flipping above the pointer near the bottom screen edge and clamping within `12px` screen padding.
  3. **Tier 3 (Bottom-center fallback)**: Falls back to bottom-center `zwlr_layer_shell_v1` (`Anchor::Bottom`, `48px` bottom margin, exclusive zone `0`) when pointer probing is unavailable.
- **Mode indicator pill**: Displays for `1.1s` on language change with an empty click-through input region, hiding immediately on window switch or when a candidate card opens. Fill uses `#0071E3` (Apple blue) for `VI`, `#C9342B` (Apple crimson) for `ZH`, and `#48484A` (graphite) for `EN`, with a subtle `1px` inner highlight rim and white SDF glyphs shared with the tray icon.
- **Candidate card**: Uses `#ffffff` (`rgba(0, 0, 0, 0.16)` border) in Light mode and `#272729` (`rgba(255, 255, 255, 0.16)` border) in Dark mode, Apple crimson badge tint and ink for `ZH`, and `#0071E3` selected candidate pill with `#ffffff` ink. Pointer input stays enabled for hover feedback and left-click selection.

### Optional standalone fallback popup (`gui/wayland_vinput_candidates.py`)

`wayland-vinput candidate-ui` remains available as an optional standalone GTK4 `Gtk4LayerShell` fallback sharing `gui/style.css` tokens (including `.vinput-cand-badge.badge-zh` crimson styling) and `gui.json` theme sync. It is not required when `wayland-vinput-tray.service` is running.

### App icon

`packaging/wayland-vinput.svg` is a pure vector (`512x512` `viewBox`) 3D sculpted Apple Blue (`#0071E3`) mechanical keycap on a transparent canvas with pure `<path>` white `VIN` lettering, a centered tactile homing bar, a top-right language switch arrow pair, a deep-dish top face inside a lighter collar, and zero `<text>` or embedded `<image>` elements.

## Anti-generic-AI do and don't checklist

### Do

- Apply the saved theme preference (`system`, `light`, or `dark`) from `gui.json` to `Adw.StyleManager` on startup, and sync `.vinput-light` and `.vinput-dark` from `Adw.StyleManager.get_default().get_dark()` on startup and `notify::dark`.
- Keep all interactive labels plain text (`use_markup=False`) so user-entered `app_id` patterns and macro strings containing `&` or `<` never break Pango rendering.
- Keep preference lists dense and scannable, with one active profile list visible at a time on **App Profiles**.
- Use flat `6px` radius buttons, keycaps, and tags everywhere outside search bars and switches.

### Don't

- Do not add a large Hero banner card or gradient emblem to the **General** page.
- Do not apply `border-radius: 999px` to regular buttons, macro triggers, or status badges.
- Do not use decorative colors outside Apple blue for interactive controls and semantic Apple crimson reserved for `ZH` language identity.
- Do not use `font-weight: 500`, decorative `box-shadow`, or `linear-gradient` / `radial-gradient` in `gui/style.css`.
- Do not stack all three App Profile lists vertically in one long scrolling column.

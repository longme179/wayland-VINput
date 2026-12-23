use std::fs::File;
use std::io::{self, ErrorKind, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::time::{Duration, Instant};

use rustix::fs::{MemfdFlags, memfd_create};
use wayland_client::backend::{ReadEventsGuard, WaylandError};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_region, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop};
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
    zwp_input_method_v2::{self, ZwpInputMethodV2},
    zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2,
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

use crate::ipc::IpcStateEvent;
use crate::tray::{
    BadgeKind, badge_kind_for_state, badge_palette, glyph_distance, lerp_rgb, sd_rounded_box,
    to_u8_channel,
};

pub const MODE_POPUP_DURATION: Duration = Duration::from_millis(1100);
pub const PILL_LOGICAL_WIDTH: i32 = 46;
pub const PILL_LOGICAL_HEIGHT: i32 = 26;
pub const PILL_BUFFER_SCALE: i32 = 2;
pub const PILL_BUFFER_WIDTH: i32 = PILL_LOGICAL_WIDTH * PILL_BUFFER_SCALE;
pub const PILL_BUFFER_HEIGHT: i32 = PILL_LOGICAL_HEIGHT * PILL_BUFFER_SCALE;

const PILL_CORNER_RADIUS_LOGICAL: f32 = 8.0;
const LAYER_BOTTOM_MARGIN: i32 = 48;
const LAYER_NAMESPACE: &str = "wayland-vinput-mode-indicator";

pub fn should_show_mode_popup(
    prev: Option<&IpcStateEvent>,
    next: &IpcStateEvent,
) -> Option<BadgeKind> {
    let prev = prev?;
    if next.candidate.is_some() || prev.window_id != next.window_id {
        return None;
    }
    let prev_badge = badge_kind_for_state(prev);
    let next_badge = badge_kind_for_state(next);
    if prev_badge != next_badge {
        Some(next_badge)
    } else {
        None
    }
}

pub fn render_pill_argb8888(kind: BadgeKind, width: i32, height: i32) -> Vec<u8> {
    if width <= 0 || height <= 0 {
        return Vec::new();
    }

    let w_usize = width as usize;
    let h_usize = height as usize;
    let mut data = vec![0u8; w_usize * h_usize * 4];
    let w = width as f32;
    let h = height as f32;
    let half_w = (w * 0.5 - 0.5).max(0.5);
    let half_h = (h * 0.5 - 0.5).max(0.5);
    let corner_radius = (h * (PILL_CORNER_RADIUS_LOGICAL / PILL_LOGICAL_HEIGHT as f32))
        .min(half_w)
        .min(half_h);
    let rim_width = (h / PILL_LOGICAL_HEIGHT as f32).max(1.0);
    let glyph_scale = (h * 0.62).min(w * 0.42);
    let palette = badge_palette(kind);

    for py in 0..h_usize {
        let cy = (py as f32 + 0.5) - h * 0.5;
        for px in 0..w_usize {
            let cx = (px as f32 + 0.5) - w * 0.5;
            let pill_sd = sd_rounded_box(cx, cy, half_w, half_h, corner_radius);
            let pill_alpha = (0.5 - pill_sd).clamp(0.0, 1.0);
            if pill_alpha <= 0.0 {
                continue;
            }

            let mut rgb = palette.fill_rgb;
            let edge_factor = ((pill_sd + rim_width) / rim_width).clamp(0.0, 1.0);
            let top_bias = if cy < 0.0 { 1.0 } else { 0.55 };
            let rim_band = edge_factor * palette.rim_strength * top_bias;
            if rim_band > 0.0 {
                rgb = lerp_rgb(rgb, palette.rim_rgb, rim_band);
            }

            let gx = cx / glyph_scale;
            let gy = cy / glyph_scale;
            let glyph_sd_px = glyph_distance(kind, gx, gy) * glyph_scale;
            let glyph_alpha = (0.5 - glyph_sd_px).clamp(0.0, 1.0);
            if glyph_alpha > 0.0 {
                rgb = lerp_rgb(rgb, palette.glyph_rgb, glyph_alpha);
            }

            let a = to_u8_channel(pill_alpha * 255.0);
            let r = to_u8_channel(rgb[0] * pill_alpha).min(a);
            let g = to_u8_channel(rgb[1] * pill_alpha).min(a);
            let b = to_u8_channel(rgb[2] * pill_alpha).min(a);
            let pixel = ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);

            let offset = (py * w_usize + px) * 4;
            data[offset..offset + 4].copy_from_slice(&pixel.to_ne_bytes());
        }
    }

    data
}

struct PillBuffers {
    pool: wl_shm_pool::WlShmPool,
    vi: wl_buffer::WlBuffer,
    zh: wl_buffer::WlBuffer,
    en: wl_buffer::WlBuffer,
    width: i32,
    height: i32,
    scale: i32,
}

impl PillBuffers {
    fn allocate(
        shm: &wl_shm::WlShm,
        scale: i32,
        qh: &QueueHandle<PopupState>,
    ) -> io::Result<Self> {
        let width = PILL_LOGICAL_WIDTH * scale;
        let height = PILL_LOGICAL_HEIGHT * scale;
        let stride = width * 4;
        let frame_bytes = stride * height;
        let total_bytes = frame_bytes * 3;

        let vi_bytes = render_pill_argb8888(BadgeKind::Vietnamese, width, height);
        let zh_bytes = render_pill_argb8888(BadgeKind::Chinese, width, height);
        let en_bytes = render_pill_argb8888(BadgeKind::English, width, height);

        let fd = memfd_create(c"wayland-vinput-mode-pill", MemfdFlags::CLOEXEC)
            .map_err(|err| io::Error::from_raw_os_error(err.raw_os_error()))?;
        let mut file = File::from(fd);
        file.write_all(&vi_bytes)?;
        file.write_all(&zh_bytes)?;
        file.write_all(&en_bytes)?;
        file.flush()?;

        let pool = shm.create_pool(file.as_fd(), total_bytes, qh, ());
        let vi = pool.create_buffer(0, width, height, stride, wl_shm::Format::Argb8888, qh, ());
        let zh = pool.create_buffer(
            frame_bytes,
            width,
            height,
            stride,
            wl_shm::Format::Argb8888,
            qh,
            (),
        );
        let en = pool.create_buffer(
            frame_bytes * 2,
            width,
            height,
            stride,
            wl_shm::Format::Argb8888,
            qh,
            (),
        );

        Ok(Self {
            pool,
            vi,
            zh,
            en,
            width,
            height,
            scale,
        })
    }

    fn buffer_for(&self, kind: BadgeKind) -> Option<&wl_buffer::WlBuffer> {
        match kind {
            BadgeKind::Vietnamese => Some(&self.vi),
            BadgeKind::Chinese => Some(&self.zh),
            BadgeKind::English => Some(&self.en),
            BadgeKind::Offline => None,
        }
    }

    fn destroy(self) {
        self.vi.destroy();
        self.zh.destroy();
        self.en.destroy();
        self.pool.destroy();
    }
}

struct CaretOverlay {
    input_method: ZwpInputMethodV2,
    surface: wl_surface::WlSurface,
    popup_surface: ZwpInputPopupSurfaceV2,
    pending_active: bool,
    active: bool,
    visible: bool,
}

impl CaretOverlay {
    fn destroy(self) {
        self.popup_surface.destroy();
        self.surface.destroy();
        self.input_method.destroy();
    }
}

#[derive(Clone, Copy)]
enum LayerPhase {
    AwaitingConfigure(BadgeKind),
    Mapped,
}

struct LayerOverlay {
    surface: wl_surface::WlSurface,
    layer_surface: ZwlrLayerSurfaceV1,
    phase: LayerPhase,
}

impl LayerOverlay {
    fn destroy(self) {
        self.layer_surface.destroy();
        self.surface.destroy();
    }
}

#[derive(Default)]
struct PopupState {
    seat: Option<wl_seat::WlSeat>,
    compositor: Option<wl_compositor::WlCompositor>,
    compositor_version: u32,
    shm: Option<wl_shm::WlShm>,
    im_manager: Option<ZwpInputMethodManagerV2>,
    layer_shell: Option<ZwlrLayerShellV1>,
    buffers: Option<PillBuffers>,
    caret: Option<CaretOverlay>,
    layer: Option<LayerOverlay>,
    hide_at: Option<Instant>,
    registry_frozen: bool,
}

impl PopupState {
    fn attach_and_commit(&self, surface: &wl_surface::WlSurface, kind: BadgeKind) -> bool {
        let Some(buffers) = self.buffers.as_ref() else {
            return false;
        };
        let Some(buffer) = buffers.buffer_for(kind) else {
            return false;
        };
        surface.attach(Some(buffer), 0, 0);
        if self.compositor_version >= 4 {
            surface.damage_buffer(0, 0, buffers.width, buffers.height);
        } else {
            surface.damage(0, 0, PILL_LOGICAL_WIDTH, PILL_LOGICAL_HEIGHT);
        }
        surface.commit();
        true
    }

    fn make_click_through_surface(
        &self,
        qh: &QueueHandle<Self>,
    ) -> Option<wl_surface::WlSurface> {
        let compositor = self.compositor.as_ref()?;
        let surface = compositor.create_surface(qh, ());
        let empty = compositor.create_region(qh, ());
        surface.set_input_region(Some(&empty));
        empty.destroy();
        let scale = self.buffers.as_ref().map_or(1, |b| b.scale);
        if scale > 1 {
            surface.set_buffer_scale(scale);
        }
        Some(surface)
    }

    fn hide_caret(&mut self) -> bool {
        let Some(caret) = self.caret.as_mut() else {
            return false;
        };
        if !caret.visible {
            return false;
        }
        caret.surface.attach(None, 0, 0);
        caret.surface.commit();
        caret.visible = false;
        true
    }

    fn hide_layer(&mut self) -> bool {
        let Some(layer) = self.layer.take() else {
            return false;
        };
        layer.destroy();
        true
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for PopupState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if state.registry_frozen {
            return;
        }
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_seat" if state.seat.is_none() => {
                    state.seat = Some(registry.bind::<wl_seat::WlSeat, _, _>(name, 1, qh, ()));
                }
                "wl_compositor" if state.compositor.is_none() => {
                    let bound_ver = version.clamp(1, 4);
                    state.compositor =
                        Some(registry.bind::<wl_compositor::WlCompositor, _, _>(
                            name, bound_ver, qh, (),
                        ));
                    state.compositor_version = bound_ver;
                }
                "wl_shm" if state.shm.is_none() => {
                    state.shm = Some(registry.bind::<wl_shm::WlShm, _, _>(name, 1, qh, ()));
                }
                "zwp_input_method_manager_v2" if state.im_manager.is_none() => {
                    state.im_manager = Some(
                        registry.bind::<ZwpInputMethodManagerV2, _, _>(name, 1, qh, ()),
                    );
                }
                "zwlr_layer_shell_v1" if state.layer_shell.is_none() => {
                    let bound_ver = version.clamp(1, 4);
                    state.layer_shell = Some(
                        registry.bind::<ZwlrLayerShellV1, _, _>(name, bound_ver, qh, ()),
                    );
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<ZwpInputMethodV2, ()> for PopupState {
    fn event(
        state: &mut Self,
        _proxy: &ZwpInputMethodV2,
        event: zwp_input_method_v2::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            zwp_input_method_v2::Event::Activate => {
                if let Some(caret) = state.caret.as_mut() {
                    caret.pending_active = true;
                }
            }
            zwp_input_method_v2::Event::Deactivate => {
                if let Some(caret) = state.caret.as_mut() {
                    caret.pending_active = false;
                }
            }
            zwp_input_method_v2::Event::Done => {
                if let Some(caret) = state.caret.as_mut() {
                    caret.active = caret.pending_active;
                    if !caret.active && caret.visible {
                        caret.surface.attach(None, 0, 0);
                        caret.surface.commit();
                        caret.visible = false;
                        if state.layer.is_none() {
                            state.hide_at = None;
                        }
                    }
                }
            }
            zwp_input_method_v2::Event::Unavailable => {
                if let Some(caret) = state.caret.take() {
                    caret.destroy();
                }
                if state.layer.is_none() {
                    state.hide_at = None;
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, ()> for PopupState {
    fn event(
        state: &mut Self,
        proxy: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure { serial, .. } => {
                let mut mapped_commit = false;
                let pending_kind = match state.layer.as_mut() {
                    Some(layer) if layer.layer_surface.id() == proxy.id() => {
                        layer.layer_surface.ack_configure(serial);
                        match layer.phase {
                            LayerPhase::AwaitingConfigure(kind) => {
                                layer.phase = LayerPhase::Mapped;
                                Some(kind)
                            }
                            LayerPhase::Mapped => {
                                mapped_commit = true;
                                None
                            }
                        }
                    }
                    _ => None,
                };
                if let Some(kind) = pending_kind
                    && let Some(surface) = state.layer.as_ref().map(|l| l.surface.clone())
                {
                    state.attach_and_commit(&surface, kind);
                } else if mapped_commit
                    && let Some(layer) = state.layer.as_ref()
                {
                    layer.surface.commit();
                }
            }
            zwlr_layer_surface_v1::Event::Closed => {
                if state
                    .layer
                    .as_ref()
                    .is_some_and(|l| l.layer_surface.id() == proxy.id())
                {
                    state.hide_layer();
                    if state.caret.as_ref().is_none_or(|c| !c.visible) {
                        state.hide_at = None;
                    }
                }
            }
            _ => {}
        }
    }
}

delegate_noop!(PopupState: ignore wl_compositor::WlCompositor);
delegate_noop!(PopupState: ignore wl_surface::WlSurface);
delegate_noop!(PopupState: ignore wl_region::WlRegion);
delegate_noop!(PopupState: ignore wl_shm::WlShm);
delegate_noop!(PopupState: ignore wl_shm_pool::WlShmPool);
delegate_noop!(PopupState: ignore wl_buffer::WlBuffer);
delegate_noop!(PopupState: ignore wl_seat::WlSeat);
delegate_noop!(PopupState: ignore ZwpInputMethodManagerV2);
delegate_noop!(PopupState: ignore ZwpInputPopupSurfaceV2);
delegate_noop!(PopupState: ignore ZwlrLayerShellV1);

pub struct CaretModePopup {
    conn: Connection,
    event_queue: EventQueue<PopupState>,
    state: PopupState,
}

impl CaretModePopup {
    pub fn connect() -> io::Result<Option<Self>> {
        let Ok(conn) = Connection::connect_to_env() else {
            return Ok(None);
        };
        let mut event_queue = conn.new_event_queue::<PopupState>();
        let qh = event_queue.handle();
        let _registry = conn.display().get_registry(&qh, ());

        let mut state = PopupState::default();
        event_queue
            .roundtrip(&mut state)
            .map_err(|err| io::Error::other(format!("Wayland registry roundtrip failed: {err}")))?;
        state.registry_frozen = true;

        let Some(shm) = state.shm.take() else {
            return Ok(None);
        };
        if state.compositor.is_none() {
            return Ok(None);
        }

        let has_im = state.im_manager.is_some() && state.seat.is_some();
        let has_layer = state.layer_shell.is_some();
        if !has_im && !has_layer {
            if let Some(im_manager) = state.im_manager.take() {
                im_manager.destroy();
            }
            return Ok(None);
        }

        let scale = if state.compositor_version >= 3 {
            PILL_BUFFER_SCALE
        } else {
            1
        };
        state.buffers = Some(PillBuffers::allocate(&shm, scale, &qh)?);

        if let Some(im_manager) = state.im_manager.take() {
            if let Some(seat) = state.seat.take() {
                let input_method = im_manager.get_input_method(&seat, &qh, ());
                if let Some(surface) = state.make_click_through_surface(&qh) {
                    let popup_surface = input_method.get_input_popup_surface(&surface, &qh, ());
                    state.caret = Some(CaretOverlay {
                        input_method,
                        surface,
                        popup_surface,
                        pending_active: false,
                        active: false,
                        visible: false,
                    });
                    im_manager.destroy();
                    event_queue.roundtrip(&mut state).map_err(|err| {
                        io::Error::other(format!("Wayland input-method roundtrip failed: {err}"))
                    })?;
                } else {
                    input_method.destroy();
                    im_manager.destroy();
                }
            } else {
                im_manager.destroy();
            }
        }

        if state.caret.is_none() && state.layer_shell.is_none() {
            return Ok(None);
        }

        let _ = conn.flush();
        Ok(Some(Self {
            conn,
            event_queue,
            state,
        }))
    }

    pub fn as_fd(&self) -> BorrowedFd<'_> {
        self.conn.as_fd()
    }

    pub(crate) fn prepare_read(&mut self) -> Option<ReadEventsGuard> {
        loop {
            if self.event_queue.dispatch_pending(&mut self.state).is_err() {
                return None;
            }
            match self.conn.flush() {
                Ok(()) => {}
                Err(WaylandError::Io(err)) if err.kind() == ErrorKind::WouldBlock => {}
                Err(_) => return None,
            }
            if let Some(guard) = self.event_queue.prepare_read() {
                return Some(guard);
            }
        }
    }

    pub(crate) fn finish_read(&mut self, guard: ReadEventsGuard, readable: bool) -> bool {
        if readable {
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(err)) if err.kind() == ErrorKind::WouldBlock => {}
                Err(_) => return false,
            }
        } else {
            drop(guard);
        }
        if self.event_queue.dispatch_pending(&mut self.state).is_err() {
            return false;
        }
        match self.conn.flush() {
            Ok(()) => true,
            Err(WaylandError::Io(err)) if err.kind() == ErrorKind::WouldBlock => true,
            Err(_) => false,
        }
    }

    pub fn dispatch(&mut self) -> bool {
        let Some(guard) = self.prepare_read() else {
            return false;
        };
        self.finish_read(guard, true)
    }

    pub fn show(&mut self, kind: BadgeKind, now: Instant) {
        if kind == BadgeKind::Offline {
            self.hide();
            return;
        }

        self.state.hide_at = Some(now + MODE_POPUP_DURATION);

        if self.state.caret.as_ref().is_some_and(|c| c.active) {
            self.state.hide_layer();
            let surface = self.state.caret.as_ref().map(|c| c.surface.clone());
            if let Some(surface) = surface
                && self.state.attach_and_commit(&surface, kind)
                && let Some(caret) = self.state.caret.as_mut()
            {
                caret.visible = true;
            }
            let _ = self.conn.flush();
            return;
        }

        self.state.hide_caret();
        if let Some(layer) = self.state.layer.as_mut() {
            match layer.phase {
                LayerPhase::Mapped => {
                    let surface = layer.surface.clone();
                    self.state.attach_and_commit(&surface, kind);
                }
                LayerPhase::AwaitingConfigure(_) => {
                    layer.phase = LayerPhase::AwaitingConfigure(kind);
                }
            }
            let _ = self.conn.flush();
            return;
        }

        let qh = self.event_queue.handle();
        let Some(layer_shell) = self.state.layer_shell.as_ref() else {
            self.state.hide_at = None;
            return;
        };
        let Some(surface) = self.state.make_click_through_surface(&qh) else {
            self.state.hide_at = None;
            return;
        };
        let layer_surface = layer_shell.get_layer_surface(
            &surface,
            None,
            Layer::Overlay,
            LAYER_NAMESPACE.to_string(),
            &qh,
            (),
        );
        layer_surface.set_size(PILL_LOGICAL_WIDTH as u32, PILL_LOGICAL_HEIGHT as u32);
        layer_surface.set_anchor(Anchor::Bottom);
        layer_surface.set_margin(0, 0, LAYER_BOTTOM_MARGIN, 0);
        layer_surface.set_exclusive_zone(0);
        layer_surface.set_keyboard_interactivity(KeyboardInteractivity::None);
        surface.commit();

        self.state.layer = Some(LayerOverlay {
            surface,
            layer_surface,
            phase: LayerPhase::AwaitingConfigure(kind),
        });
        let _ = self.conn.flush();
    }

    pub fn hide(&mut self) {
        let changed = self.state.hide_caret() | self.state.hide_layer();
        self.state.hide_at = None;
        if changed {
            let _ = self.conn.flush();
        }
    }

    pub fn hide_deadline(&self) -> Option<Instant> {
        self.state.hide_at
    }

    pub fn reconcile_timeout(&mut self, now: Instant) {
        if self.state.hide_at.is_some_and(|deadline| now >= deadline) {
            self.hide();
        }
    }
}

impl Drop for CaretModePopup {
    fn drop(&mut self) {
        self.state.hide_layer();
        if let Some(caret) = self.state.caret.take() {
            caret.destroy();
        }
        if let Some(buffers) = self.state.buffers.take() {
            buffers.destroy();
        }
        let _ = self.conn.flush();
    }
}

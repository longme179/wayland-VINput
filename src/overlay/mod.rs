pub(crate) mod pangocairo;
mod protocol;
pub mod render;
mod shm;
mod theme_watch;

use std::io::{self, ErrorKind};
use std::os::fd::{AsFd, BorrowedFd};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use wayland_client::backend::{ObjectId, ReadEventsGuard, WaylandError};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_pointer, wl_seat, wl_shm, wl_surface,
};
use wayland_client::{Connection, EventQueue, Proxy, QueueHandle};
use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
    zwp_input_method_v2::ZwpInputMethodV2,
    zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2,
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

use crate::engines::CandidateState;
use crate::tray::BadgeKind;

use shm::{CandidateFrame, PillBuffers, create_shm_frame};
use theme_watch::ThemeWatcher;

pub use render::{
    FOCUS_MODE_POPUP_DURATION, HitRect, MAX_CANDIDATE_CARD_WIDTH, MODE_POPUP_DURATION,
    OverlayPrefs, OverlayTheme, PILL_BUFFER_HEIGHT, PILL_BUFFER_SCALE, PILL_BUFFER_WIDTH,
    PILL_LOGICAL_HEIGHT, PILL_LOGICAL_WIDTH, RenderedCandidateCard, compute_near_cursor_margins,
    is_lockscreen_or_unfocused_transition, is_valid_caret_rect, load_overlay_prefs,
    load_overlay_theme, render_candidate_card, render_candidate_card_with_hover,
    render_pill_argb8888, save_show_mode_popup_pref, should_show_mode_popup,
    should_show_mode_popup_with_options,
};

pub const DEACTIVATE_GRACE: Duration = Duration::from_millis(150);

const LAYER_BOTTOM_MARGIN: i32 = 48;
const OVERLAY_LAYER_NAMESPACE: &str = "wayland-vinput-overlay";
const PROBE_LAYER_NAMESPACE: &str = "wayland-vinput-pointer-probe";
const MAX_RETIRED_BUFFERS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayAction {
    SelectCandidate(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LayerRole {
    Probe,
    Overlay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaretContent {
    Hidden,
    ModePill(BadgeKind),
    Candidate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LayerPlacement {
    NearCursor,
    BottomFallback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LayerContent {
    ModePill(BadgeKind),
    Candidate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LayerPhase {
    AwaitingConfigure(LayerContent),
    Mapped,
}

#[derive(Debug, Clone, Copy)]
struct CursorAnchor {
    cursor_x: f64,
    cursor_y: f64,
    out_w: i32,
    out_h: i32,
}

struct CaretChannel {
    input_method: ZwpInputMethodV2,
    surface: wl_surface::WlSurface,
    popup_surface: ZwpInputPopupSurfaceV2,
    pending_active: bool,
    had_deactivate_in_batch: bool,
    rect_updated_in_batch: bool,
    active: bool,
    rect: Option<(i32, i32, i32, i32)>,
    content: CaretContent,
    click_through: bool,
}

impl CaretChannel {
    fn has_valid_caret(&self) -> bool {
        self.active
            && self
                .rect
                .is_some_and(|(x, y, w, h)| is_valid_caret_rect(x, y, w, h))
    }

    fn destroy(self) {
        self.popup_surface.destroy();
        self.surface.destroy();
        self.input_method.destroy();
    }
}

struct LayerOverlay {
    surface: wl_surface::WlSurface,
    layer_surface: ZwlrLayerSurfaceV1,
    phase: LayerPhase,
    placement: LayerPlacement,
    content: LayerContent,
    configured_size: Option<(i32, i32)>,
    pending_size: (i32, i32),
}

impl LayerOverlay {
    fn destroy(self) {
        self.layer_surface.destroy();
        self.surface.destroy();
    }
}

struct ProbeState {
    surface_id: ObjectId,
    configured_size: Option<(i32, i32)>,
    entered_pos: Option<(f64, f64)>,
}

struct PointerFocus {
    surface_id: ObjectId,
    x: f64,
    y: f64,
}

fn set_surface_input_region(
    compositor: &wl_compositor::WlCompositor,
    surface: &wl_surface::WlSurface,
    click_through: bool,
    qh: &QueueHandle<OverlayState>,
) {
    if click_through {
        let empty = compositor.create_region(qh, ());
        surface.set_input_region(Some(&empty));
        empty.destroy();
    } else {
        surface.set_input_region(None);
    }
}

struct OverlayState {
    seat: Option<wl_seat::WlSeat>,
    pointer: Option<wl_pointer::WlPointer>,
    compositor: Option<wl_compositor::WlCompositor>,
    compositor_version: u32,
    shm: Option<wl_shm::WlShm>,
    im_manager: Option<ZwpInputMethodManagerV2>,
    layer_shell: Option<ZwlrLayerShellV1>,
    viewporter: Option<WpViewporter>,
    pill_buffers: Option<PillBuffers>,
    caret: Option<CaretChannel>,
    layer: Option<LayerOverlay>,
    probe: Option<ProbeState>,
    pointer_focus: Option<PointerFocus>,
    theme: OverlayTheme,
    show_mode_popup: bool,
    show_mode_popup_on_focus_change: bool,
    scale: i32,
    active_candidate: Option<CandidateState>,
    hovered_candidate: Option<usize>,
    hit_rects: Vec<HitRect>,
    current_candidate_frame: Option<CandidateFrame>,
    retired_buffers: Vec<wl_buffer::WlBuffer>,
    session_anchor: Option<CursorAnchor>,
    session_probed: bool,
    pill_anchor: Option<CursorAnchor>,
    hide_at: Option<Instant>,
    deactivate_grace_until: Option<Instant>,
    pending_actions: Vec<OverlayAction>,
    registry_frozen: bool,
}

impl Default for OverlayState {
    fn default() -> Self {
        Self {
            seat: None,
            pointer: None,
            compositor: None,
            compositor_version: 1,
            shm: None,
            im_manager: None,
            layer_shell: None,
            viewporter: None,
            pill_buffers: None,
            caret: None,
            layer: None,
            probe: None,
            pointer_focus: None,
            theme: OverlayTheme::Dark,
            show_mode_popup: true,
            show_mode_popup_on_focus_change: false,
            scale: 1,
            active_candidate: None,
            hovered_candidate: None,
            hit_rects: Vec::new(),
            current_candidate_frame: None,
            retired_buffers: Vec::new(),
            session_anchor: None,
            session_probed: false,
            pill_anchor: None,
            hide_at: None,
            deactivate_grace_until: None,
            pending_actions: Vec::new(),
            registry_frozen: false,
        }
    }
}

impl OverlayState {
    fn retire_candidate_frame(&mut self, frame: CandidateFrame) {
        self.retired_buffers.push(frame.buffer);
        while self.retired_buffers.len() > MAX_RETIRED_BUFFERS {
            let old = self.retired_buffers.remove(0);
            old.destroy();
        }
    }

    fn replace_candidate_frame(&mut self, frame: CandidateFrame) {
        if let Some(prev) = self.current_candidate_frame.replace(frame) {
            if !prev.attached || prev.released {
                prev.buffer.destroy();
            } else {
                self.retire_candidate_frame(prev);
            }
        }
    }

    fn destroy_all_candidate_buffers(&mut self) {
        if let Some(frame) = self.current_candidate_frame.take() {
            frame.buffer.destroy();
        }
        for buf in self.retired_buffers.drain(..) {
            buf.destroy();
        }
    }

    fn damage_and_commit(
        &self,
        surface: &wl_surface::WlSurface,
        logical_w: i32,
        logical_h: i32,
        scale: i32,
    ) {
        if self.compositor_version >= 4 {
            surface.damage_buffer(0, 0, logical_w * scale, logical_h * scale);
        } else {
            surface.damage(0, 0, logical_w, logical_h);
        }
        surface.commit();
    }

    fn attach_pill_and_commit(&self, surface: &wl_surface::WlSurface, kind: BadgeKind) -> bool {
        let Some(buffers) = self.pill_buffers.as_ref() else {
            return false;
        };
        let Some(buffer) = buffers.buffer_for(kind) else {
            return false;
        };
        if buffers.scale > 1 {
            surface.set_buffer_scale(buffers.scale);
        }
        surface.attach(Some(buffer), 0, 0);
        self.damage_and_commit(surface, PILL_LOGICAL_WIDTH, PILL_LOGICAL_HEIGHT, buffers.scale);
        true
    }

    fn attach_candidate_and_commit(&mut self, surface: &wl_surface::WlSurface) -> bool {
        let Some(frame) = self.current_candidate_frame.as_mut() else {
            return false;
        };
        let width = frame.width;
        let height = frame.height;
        let scale = frame.scale;
        if scale > 1 {
            surface.set_buffer_scale(scale);
        }
        surface.attach(Some(&frame.buffer), 0, 0);
        frame.attached = true;
        frame.released = false;
        self.damage_and_commit(surface, width, height, scale);
        true
    }

    fn create_surface(
        &self,
        click_through: bool,
        qh: &QueueHandle<Self>,
    ) -> Option<wl_surface::WlSurface> {
        let compositor = self.compositor.as_ref()?;
        let surface = compositor.create_surface(qh, ());
        set_surface_input_region(compositor, &surface, click_through, qh);
        if self.scale > 1 {
            surface.set_buffer_scale(self.scale);
        }
        Some(surface)
    }

    fn hide_caret(&mut self) -> bool {
        let Some(caret) = self.caret.as_mut() else {
            return false;
        };
        let surface_id = caret.surface.id();
        if !caret.active {
            caret.rect = None;
        }
        let was_hidden = caret.content == CaretContent::Hidden;
        let was_candidate = caret.content == CaretContent::Candidate;
        if !was_hidden {
            caret.surface.attach(None, 0, 0);
            caret.surface.commit();
            caret.content = CaretContent::Hidden;
        }
        self.deactivate_grace_until = None;
        if self
            .pointer_focus
            .as_ref()
            .is_some_and(|f| f.surface_id == surface_id)
        {
            self.pointer_focus = None;
            self.hovered_candidate = None;
        } else if was_candidate {
            self.hovered_candidate = None;
        }
        !was_hidden
    }

    fn hide_layer(&mut self) -> bool {
        let Some(layer) = self.layer.take() else {
            return false;
        };
        if self
            .pointer_focus
            .as_ref()
            .is_some_and(|f| f.surface_id == layer.surface.id())
        {
            self.pointer_focus = None;
            self.hovered_candidate = None;
        } else if layer.content == LayerContent::Candidate {
            self.hovered_candidate = None;
        }
        layer.destroy();
        true
    }

    fn is_candidate_surface(&self, id: &ObjectId) -> bool {
        if let Some(layer) = self.layer.as_ref()
            && layer.content == LayerContent::Candidate
            && layer.surface.id() == *id
        {
            return true;
        }
        if let Some(caret) = self.caret.as_ref()
            && caret.active
            && caret.content == CaretContent::Candidate
            && caret.surface.id() == *id
        {
            return true;
        }
        false
    }

    fn hit_test(&self, x: f64, y: f64) -> Option<usize> {
        self.hit_rects
            .iter()
            .find(|rect| rect.contains(x, y))
            .map(|rect| rect.index)
    }

    fn update_candidate_layer(&mut self, card_w: i32, card_h: i32) -> bool {
        let Some(layer) = self.layer.as_mut() else {
            return false;
        };
        if layer.content != LayerContent::Candidate {
            return false;
        }
        let next_size = (card_w, card_h);
        if layer.phase == LayerPhase::Mapped && layer.configured_size == Some(next_size) {
            let surface = layer.surface.clone();
            return self.attach_candidate_and_commit(&surface);
        }
        if matches!(layer.phase, LayerPhase::AwaitingConfigure(_)) && layer.pending_size == next_size
        {
            return true;
        }
        layer.layer_surface.set_size(card_w as u32, card_h as u32);
        if layer.placement == LayerPlacement::NearCursor
            && let Some(anchor) = self.session_anchor
        {
            let (left, top) = compute_near_cursor_margins(
                anchor.cursor_x,
                anchor.cursor_y,
                anchor.out_w,
                anchor.out_h,
                card_w,
                card_h,
            );
            layer.layer_surface.set_margin(top, 0, 0, left);
        }
        layer.pending_size = next_size;
        layer.phase = LayerPhase::AwaitingConfigure(LayerContent::Candidate);
        layer.surface.commit();
        true
    }

    fn rerender_active_candidate_in_place(&mut self, qh: &QueueHandle<Self>) -> bool {
        let has_active_caret_candidate = self
            .caret
            .as_ref()
            .is_some_and(|c| c.active && c.content == CaretContent::Candidate);
        let has_layer_candidate = self
            .layer
            .as_ref()
            .is_some_and(|l| l.content == LayerContent::Candidate);
        if !has_active_caret_candidate && !has_layer_candidate {
            return false;
        }

        let Some(candidate) = self.active_candidate.as_ref() else {
            return false;
        };
        let Some(card) =
            render_candidate_card_with_hover(candidate, self.theme, self.scale, self.hovered_candidate)
        else {
            return false;
        };
        let Some(shm) = self.shm.as_ref() else {
            return false;
        };
        let Ok(frame) = create_shm_frame(shm, &card, qh) else {
            return false;
        };
        self.hit_rects = card.hit_rects;
        self.replace_candidate_frame(frame);

        if let Some(caret) = self.caret.as_ref()
            && caret.active
            && caret.content == CaretContent::Candidate
        {
            let surface = caret.surface.clone();
            return self.attach_candidate_and_commit(&surface);
        }

        self.update_candidate_layer(card.width, card.height)
    }
}

pub struct UnifiedOverlay {
    conn: Connection,
    event_queue: EventQueue<OverlayState>,
    state: OverlayState,
    theme_watcher: Option<ThemeWatcher>,
}

impl UnifiedOverlay {
    pub fn connect() -> io::Result<Option<Self>> {
        let Ok(conn) = Connection::connect_to_env() else {
            return Ok(None);
        };
        let mut event_queue = conn.new_event_queue::<OverlayState>();
        let qh = event_queue.handle();
        let _registry = conn.display().get_registry(&qh, ());

        let mut state = OverlayState::default();
        event_queue
            .roundtrip(&mut state)
            .map_err(|err| io::Error::other(format!("Wayland registry roundtrip failed: {err}")))?;
        state.registry_frozen = true;

        if state.shm.is_none() || state.compositor.is_none() {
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
        state.scale = scale;
        let prefs = load_overlay_prefs(None);
        state.theme = prefs.theme;
        state.show_mode_popup = prefs.show_mode_popup;
        state.show_mode_popup_on_focus_change = prefs.show_mode_popup_on_focus_change;

        if let Some(shm) = state.shm.as_ref() {
            state.pill_buffers = Some(PillBuffers::allocate(shm, scale, &qh)?);
        }

        if let Some(im_manager) = state.im_manager.take() {
            if let Some(seat) = state.seat.as_ref() {
                let input_method = im_manager.get_input_method(seat, &qh, ());
                if let Some(surface) = state.create_surface(true, &qh) {
                    let popup_surface = input_method.get_input_popup_surface(&surface, &qh, ());
                    state.caret = Some(CaretChannel {
                        input_method,
                        surface,
                        popup_surface,
                        pending_active: false,
                        had_deactivate_in_batch: false,
                        rect_updated_in_batch: false,
                        active: false,
                        rect: None,
                        content: CaretContent::Hidden,
                        click_through: true,
                    });
                } else {
                    input_method.destroy();
                }
            }
            im_manager.destroy();
        }

        event_queue.roundtrip(&mut state).map_err(|err| {
            io::Error::other(format!("Wayland initialization roundtrip failed: {err}"))
        })?;

        if state.caret.is_none() && state.layer_shell.is_none() {
            return Ok(None);
        }

        let theme_watcher = ThemeWatcher::try_new();
        let _ = conn.flush();
        Ok(Some(Self {
            conn,
            event_queue,
            state,
            theme_watcher,
        }))
    }

    pub fn as_fd(&self) -> BorrowedFd<'_> {
        self.conn.as_fd()
    }

    pub fn theme_fd(&self) -> Option<BorrowedFd<'_>> {
        self.theme_watcher.as_ref().map(ThemeWatcher::as_fd)
    }

    pub fn overlay_popup_prefs(&self) -> (bool, bool) {
        (
            self.state.show_mode_popup,
            self.state.show_mode_popup_on_focus_change,
        )
    }

    pub fn handle_theme_events(&mut self) -> bool {
        let Some(watcher) = self.theme_watcher.as_mut() else {
            return false;
        };
        if !watcher.drain_gui_prefs_changed() {
            return false;
        }
        let next_prefs = load_overlay_prefs(Some(&watcher.config_dir));
        let popup_changed = next_prefs.show_mode_popup != self.state.show_mode_popup
            || next_prefs.show_mode_popup_on_focus_change
                != self.state.show_mode_popup_on_focus_change;
        self.state.show_mode_popup = next_prefs.show_mode_popup;
        self.state.show_mode_popup_on_focus_change = next_prefs.show_mode_popup_on_focus_change;
        if !self.state.show_mode_popup {
            self.hide_mode_pill();
        }
        if next_prefs.theme != self.state.theme {
            self.state.theme = next_prefs.theme;
            let qh = self.event_queue.handle();
            if self.state.rerender_active_candidate_in_place(&qh) {
                let _ = self.conn.flush();
            }
        }
        popup_changed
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
        let zero = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let dead_flags = PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL;
        loop {
            let Some(guard) = self.prepare_read() else {
                return false;
            };
            let mut pfd = [PollFd::from_borrowed_fd(guard.connection_fd(), PollFlags::IN)];
            let (readable, dead) = match poll(&mut pfd, Some(&zero)) {
                Ok(n) if n > 0 => {
                    let revents = pfd[0].revents();
                    (
                        revents.contains(PollFlags::IN),
                        revents.intersects(dead_flags),
                    )
                }
                Ok(_) => (false, false),
                Err(Errno::INTR) => {
                    drop(guard);
                    continue;
                }
                Err(_) => {
                    drop(guard);
                    return false;
                }
            };
            if !readable && dead {
                drop(guard);
                return false;
            }
            if !self.finish_read(guard, readable) {
                return false;
            }
            if dead {
                return false;
            }
            if !readable {
                return true;
            }
        }
    }

    pub fn take_actions(&mut self) -> Vec<OverlayAction> {
        std::mem::take(&mut self.state.pending_actions)
    }

    fn probe_cursor_position(&mut self) -> Option<CursorAnchor> {
        self.state.pointer.as_ref()?;
        let compositor = self.state.compositor.as_ref()?.clone();
        let layer_shell = self.state.layer_shell.as_ref()?.clone();
        let viewporter = self.state.viewporter.as_ref()?.clone();
        let probe_buffer = self.state.pill_buffers.as_ref()?.probe.clone();
        let qh = self.event_queue.handle();

        self.state.hide_layer();
        let probe_surface = compositor.create_surface(&qh, ());
        let probe_viewport = viewporter.get_viewport(&probe_surface, &qh, ());
        let probe_layer = layer_shell.get_layer_surface(
            &probe_surface,
            None,
            Layer::Overlay,
            PROBE_LAYER_NAMESPACE.to_string(),
            &qh,
            LayerRole::Probe,
        );
        probe_layer.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
        probe_layer.set_size(0, 0);
        probe_layer.set_exclusive_zone(-1);
        probe_layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        probe_surface.commit();

        self.state.probe = Some(ProbeState {
            surface_id: probe_surface.id(),
            configured_size: None,
            entered_pos: None,
        });

        let mut result = None;
        if self.event_queue.roundtrip(&mut self.state).is_ok()
            && let Some((out_w, out_h)) = self.state.probe.as_ref().and_then(|p| p.configured_size)
            && out_w > 0
            && out_h > 0
        {
            probe_viewport.set_destination(out_w, out_h);
            probe_surface.attach(Some(&probe_buffer), 0, 0);
            probe_surface.commit();

            if self.event_queue.roundtrip(&mut self.state).is_ok()
                && let Some((cursor_x, cursor_y)) =
                    self.state.probe.as_ref().and_then(|p| p.entered_pos)
            {
                result = Some(CursorAnchor {
                    cursor_x,
                    cursor_y,
                    out_w,
                    out_h,
                });
            }
        }

        probe_viewport.destroy();
        probe_layer.destroy();
        probe_surface.destroy();
        self.state.probe = None;
        let _ = self.conn.flush();
        result
    }

    pub fn show_mode_pill(&mut self, kind: BadgeKind, now: Instant) {
        self.show_mode_pill_for(kind, MODE_POPUP_DURATION, now);
    }

    pub fn show_mode_pill_for(&mut self, kind: BadgeKind, duration: Duration, now: Instant) {
        if kind == BadgeKind::Offline {
            self.hide_mode_pill();
            return;
        }

        self.clear_candidate_tracking();
        self.state.hide_at = Some(now + duration);
        self.state.deactivate_grace_until = None;
        let qh = self.event_queue.handle();

        if self
            .state
            .caret
            .as_ref()
            .is_some_and(CaretChannel::has_valid_caret)
        {
            self.state.hide_layer();
            self.state.pill_anchor = None;
            let surface = self.state.caret.as_ref().map(|c| c.surface.clone());
            let needs_region = self.state.caret.as_ref().is_some_and(|c| !c.click_through);
            if let Some(surface) = surface {
                if needs_region
                    && let Some(compositor) = self.state.compositor.as_ref()
                {
                    set_surface_input_region(compositor, &surface, true, &qh);
                    if let Some(caret) = self.state.caret.as_mut() {
                        caret.click_through = true;
                    }
                }
                if self.state.attach_pill_and_commit(&surface, kind)
                    && let Some(caret) = self.state.caret.as_mut()
                {
                    caret.content = CaretContent::ModePill(kind);
                }
            }
            let _ = self.conn.flush();
            return;
        }

        self.state.hide_caret();

        if let Some(layer) = self.state.layer.as_mut()
            && matches!(layer.content, LayerContent::ModePill(_))
        {
            layer.content = LayerContent::ModePill(kind);
            if let LayerPhase::AwaitingConfigure(pending) = &mut layer.phase {
                *pending = LayerContent::ModePill(kind);
            }
            if layer.phase == LayerPhase::Mapped {
                let surface = layer.surface.clone();
                self.state.attach_pill_and_commit(&surface, kind);
            }
            let _ = self.conn.flush();
            return;
        }

        self.state.hide_layer();
        let anchor = self.state.pill_anchor.or_else(|| self.probe_cursor_position());
        self.state.pill_anchor = anchor;

        let Some(layer_shell) = self.state.layer_shell.as_ref().cloned() else {
            self.state.hide_at = None;
            return;
        };
        let Some(surface) = self.state.create_surface(true, &qh) else {
            self.state.hide_at = None;
            return;
        };
        let layer_surface = layer_shell.get_layer_surface(
            &surface,
            None,
            Layer::Overlay,
            OVERLAY_LAYER_NAMESPACE.to_string(),
            &qh,
            LayerRole::Overlay,
        );
        layer_surface.set_size(PILL_LOGICAL_WIDTH as u32, PILL_LOGICAL_HEIGHT as u32);
        let placement = match anchor {
            Some(pos) => {
                let (left, top) = compute_near_cursor_margins(
                    pos.cursor_x,
                    pos.cursor_y,
                    pos.out_w,
                    pos.out_h,
                    PILL_LOGICAL_WIDTH,
                    PILL_LOGICAL_HEIGHT,
                );
                layer_surface.set_anchor(Anchor::Top | Anchor::Left);
                layer_surface.set_margin(top, 0, 0, left);
                layer_surface.set_exclusive_zone(-1);
                LayerPlacement::NearCursor
            }
            None => {
                layer_surface.set_anchor(Anchor::Bottom);
                layer_surface.set_margin(0, 0, LAYER_BOTTOM_MARGIN, 0);
                layer_surface.set_exclusive_zone(0);
                LayerPlacement::BottomFallback
            }
        };
        layer_surface.set_keyboard_interactivity(KeyboardInteractivity::None);
        surface.commit();

        self.state.layer = Some(LayerOverlay {
            surface,
            layer_surface,
            phase: LayerPhase::AwaitingConfigure(LayerContent::ModePill(kind)),
            placement,
            content: LayerContent::ModePill(kind),
            configured_size: None,
            pending_size: (PILL_LOGICAL_WIDTH, PILL_LOGICAL_HEIGHT),
        });
        let _ = self.conn.flush();
    }

    pub fn show_candidates(&mut self, candidate: &CandidateState) {
        if candidate.preedit.is_empty() && candidate.candidates.is_empty() {
            self.hide_candidates();
            return;
        }

        self.state.hide_at = None;
        self.state.pill_anchor = None;
        self.state.deactivate_grace_until = None;
        if self.state.active_candidate.as_ref() != Some(candidate) {
            self.state.hovered_candidate = None;
        }
        self.state.active_candidate = Some(candidate.clone());

        let Some(card) = render_candidate_card_with_hover(
            candidate,
            self.state.theme,
            self.state.scale,
            self.state.hovered_candidate,
        ) else {
            self.hide_candidates();
            return;
        };

        let qh = self.event_queue.handle();
        let Some(shm) = self.state.shm.as_ref() else {
            return;
        };
        let Ok(frame) = create_shm_frame(shm, &card, &qh) else {
            return;
        };
        self.state.hit_rects = card.hit_rects;
        self.state.replace_candidate_frame(frame);

        if self
            .state
            .caret
            .as_ref()
            .is_some_and(CaretChannel::has_valid_caret)
        {
            self.state.hide_layer();
            self.state.session_anchor = None;
            self.state.session_probed = false;
            let surface = self.state.caret.as_ref().map(|c| c.surface.clone());
            let needs_region = self.state.caret.as_ref().is_some_and(|c| c.click_through);
            if let Some(surface) = surface {
                if needs_region
                    && let Some(compositor) = self.state.compositor.as_ref()
                {
                    set_surface_input_region(compositor, &surface, false, &qh);
                    if let Some(caret) = self.state.caret.as_mut() {
                        caret.click_through = false;
                    }
                }
                if self.state.attach_candidate_and_commit(&surface)
                    && let Some(caret) = self.state.caret.as_mut()
                {
                    caret.content = CaretContent::Candidate;
                }
            }
            let _ = self.conn.flush();
            return;
        }

        self.state.hide_caret();
        if self
            .state
            .layer
            .as_ref()
            .is_some_and(|l| l.content != LayerContent::Candidate)
        {
            self.state.hide_layer();
        }

        if !self.state.session_probed {
            self.state.hide_layer();
            self.state.session_anchor = self.probe_cursor_position();
            self.state.session_probed = true;
        }
        let anchor = self.state.session_anchor;

        let desired_placement = if anchor.is_some() {
            LayerPlacement::NearCursor
        } else {
            LayerPlacement::BottomFallback
        };

        if let Some(layer) = self.state.layer.as_ref()
            && layer.content == LayerContent::Candidate
            && layer.placement == desired_placement
        {
            self.state.update_candidate_layer(card.width, card.height);
            let _ = self.conn.flush();
            return;
        }

        self.state.hide_layer();
        let Some(layer_shell) = self.state.layer_shell.as_ref().cloned() else {
            return;
        };
        let Some(surface) = self.state.create_surface(false, &qh) else {
            return;
        };
        let layer_surface = layer_shell.get_layer_surface(
            &surface,
            None,
            Layer::Overlay,
            OVERLAY_LAYER_NAMESPACE.to_string(),
            &qh,
            LayerRole::Overlay,
        );
        layer_surface.set_size(card.width as u32, card.height as u32);
        match anchor {
            Some(pos) => {
                let (left, top) = compute_near_cursor_margins(
                    pos.cursor_x,
                    pos.cursor_y,
                    pos.out_w,
                    pos.out_h,
                    card.width,
                    card.height,
                );
                layer_surface.set_anchor(Anchor::Top | Anchor::Left);
                layer_surface.set_margin(top, 0, 0, left);
                layer_surface.set_exclusive_zone(-1);
            }
            None => {
                layer_surface.set_anchor(Anchor::Bottom);
                layer_surface.set_margin(0, 0, LAYER_BOTTOM_MARGIN, 0);
                layer_surface.set_exclusive_zone(0);
            }
        }
        layer_surface.set_keyboard_interactivity(KeyboardInteractivity::None);
        surface.commit();

        self.state.layer = Some(LayerOverlay {
            surface,
            layer_surface,
            phase: LayerPhase::AwaitingConfigure(LayerContent::Candidate),
            placement: desired_placement,
            content: LayerContent::Candidate,
            configured_size: None,
            pending_size: (card.width, card.height),
        });
        let _ = self.conn.flush();
    }

    fn clear_candidate_tracking(&mut self) {
        self.state.active_candidate = None;
        self.state.hovered_candidate = None;
        self.state.hit_rects.clear();
        self.state.session_anchor = None;
        self.state.session_probed = false;
    }

    pub fn hide_mode_pill(&mut self) {
        let mut changed = false;
        if self
            .state
            .caret
            .as_ref()
            .is_some_and(|c| matches!(c.content, CaretContent::ModePill(_)))
        {
            changed |= self.state.hide_caret();
        }
        if self
            .state
            .layer
            .as_ref()
            .is_some_and(|l| matches!(l.content, LayerContent::ModePill(_)))
        {
            changed |= self.state.hide_layer();
        }
        self.state.hide_at = None;
        self.state.pill_anchor = None;
        if changed {
            let _ = self.conn.flush();
        }
    }

    pub fn hide_candidates(&mut self) {
        let mut changed = false;
        if self
            .state
            .caret
            .as_ref()
            .is_some_and(|c| c.content == CaretContent::Candidate)
        {
            changed |= self.state.hide_caret();
        }
        if self
            .state
            .layer
            .as_ref()
            .is_some_and(|l| l.content == LayerContent::Candidate)
        {
            changed |= self.state.hide_layer();
        }
        self.clear_candidate_tracking();
        self.state.destroy_all_candidate_buffers();
        if changed {
            let _ = self.conn.flush();
        }
    }

    pub fn hide_all(&mut self) {
        let changed = self.state.hide_caret() | self.state.hide_layer();
        self.state.hide_at = None;
        self.state.pill_anchor = None;
        self.state.deactivate_grace_until = None;
        self.clear_candidate_tracking();
        self.state.destroy_all_candidate_buffers();
        if changed {
            let _ = self.conn.flush();
        }
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        match (self.state.hide_at, self.state.deactivate_grace_until) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    pub fn reconcile_timers(&mut self, now: Instant) {
        if self
            .state
            .deactivate_grace_until
            .is_some_and(|deadline| now >= deadline)
        {
            self.state.deactivate_grace_until = None;
            if self.state.caret.as_ref().is_some_and(|c| !c.active) {
                let hid = self.state.hide_caret();
                if let Some(candidate) = self.state.active_candidate.clone() {
                    self.show_candidates(&candidate);
                } else if hid {
                    if self.state.layer.is_none() {
                        self.state.hide_at = None;
                    }
                    let _ = self.conn.flush();
                }
            }
        }
        if self.state.hide_at.is_some_and(|deadline| now >= deadline) {
            self.hide_mode_pill();
        }
    }
}

impl Drop for UnifiedOverlay {
    fn drop(&mut self) {
        self.state.hide_layer();
        if let Some(caret) = self.state.caret.take() {
            caret.destroy();
        }
        self.state.destroy_all_candidate_buffers();
        if let Some(buffers) = self.state.pill_buffers.take() {
            buffers.destroy();
        }
        if let Some(ptr) = self.state.pointer.take()
            && ptr.version() >= 3
        {
            ptr.release();
        }
        let _ = self.conn.flush();
    }
}

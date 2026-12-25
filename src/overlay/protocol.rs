use std::time::Instant;

use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_pointer, wl_region, wl_registry, wl_seat, wl_shm, wl_shm_pool,
    wl_surface,
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
    zwp_input_method_v2::{self, ZwpInputMethodV2},
    zwp_input_popup_surface_v2::{self, ZwpInputPopupSurfaceV2},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::ZwlrLayerShellV1,
    zwlr_layer_surface_v1::{self, ZwlrLayerSurfaceV1},
};

use super::{
    CaretContent, DEACTIVATE_GRACE, LayerContent, LayerPhase, LayerRole, OverlayAction,
    OverlayState, PointerFocus,
};

const BTN_LEFT: u32 = 0x110;

impl Dispatch<wl_registry::WlRegistry, ()> for OverlayState {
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
                    let bound_ver = version.clamp(1, 5);
                    state.seat =
                        Some(registry.bind::<wl_seat::WlSeat, _, _>(name, bound_ver, qh, ()));
                }
                "wl_compositor" if state.compositor.is_none() => {
                    let bound_ver = version.clamp(1, 4);
                    state.compositor = Some(registry.bind::<wl_compositor::WlCompositor, _, _>(
                        name, bound_ver, qh, (),
                    ));
                    state.compositor_version = bound_ver;
                }
                "wl_shm" if state.shm.is_none() => {
                    state.shm = Some(registry.bind::<wl_shm::WlShm, _, _>(name, 1, qh, ()));
                }
                "zwp_input_method_manager_v2" if state.im_manager.is_none() => {
                    state.im_manager =
                        Some(registry.bind::<ZwpInputMethodManagerV2, _, _>(name, 1, qh, ()));
                }
                "zwlr_layer_shell_v1" if state.layer_shell.is_none() => {
                    let bound_ver = version.clamp(1, 4);
                    state.layer_shell =
                        Some(registry.bind::<ZwlrLayerShellV1, _, _>(name, bound_ver, qh, ()));
                }
                "wp_viewporter" if state.viewporter.is_none() => {
                    state.viewporter =
                        Some(registry.bind::<WpViewporter, _, _>(name, 1, qh, ()));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for OverlayState {
    fn event(
        state: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        {
            if caps.contains(wl_seat::Capability::Pointer) {
                if state.pointer.is_none() {
                    state.pointer = Some(seat.get_pointer(qh, ()));
                }
            } else if let Some(ptr) = state.pointer.take() {
                state.pointer_focus = None;
                if state.hovered_candidate.take().is_some() {
                    state.rerender_active_candidate_in_place(qh);
                }
                if ptr.version() >= 3 {
                    ptr.release();
                }
            }
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for OverlayState {
    fn event(
        state: &mut Self,
        _proxy: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                surface,
                surface_x,
                surface_y,
                ..
            } => {
                if let Some(probe) = state.probe.as_mut()
                    && probe.surface_id == surface.id()
                {
                    probe.entered_pos = Some((surface_x, surface_y));
                    state.pointer_focus = None;
                    state.hovered_candidate = None;
                    return;
                }
                if state.is_candidate_surface(&surface.id()) {
                    state.pointer_focus = Some(PointerFocus {
                        surface_id: surface.id(),
                        x: surface_x,
                        y: surface_y,
                    });
                    let next_hover = state.hit_test(surface_x, surface_y);
                    if next_hover != state.hovered_candidate {
                        state.hovered_candidate = next_hover;
                        state.rerender_active_candidate_in_place(qh);
                    }
                } else {
                    state.pointer_focus = None;
                    if state.hovered_candidate.take().is_some() {
                        state.rerender_active_candidate_in_place(qh);
                    }
                }
            }
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                let Some(focus) = state.pointer_focus.as_mut() else {
                    return;
                };
                focus.x = surface_x;
                focus.y = surface_y;
                let surface_id = focus.surface_id.clone();
                if state.is_candidate_surface(&surface_id) {
                    let next_hover = state.hit_test(surface_x, surface_y);
                    if next_hover != state.hovered_candidate {
                        state.hovered_candidate = next_hover;
                        state.rerender_active_candidate_in_place(qh);
                    }
                }
            }
            wl_pointer::Event::Leave { surface, .. } => {
                if state
                    .pointer_focus
                    .as_ref()
                    .is_some_and(|f| f.surface_id == surface.id())
                {
                    state.pointer_focus = None;
                    if state.hovered_candidate.take().is_some() {
                        state.rerender_active_candidate_in_place(qh);
                    }
                }
            }
            wl_pointer::Event::Button {
                button,
                state: WEnum::Value(wl_pointer::ButtonState::Pressed),
                ..
            } if button == BTN_LEFT => {
                if let Some(focus) = state.pointer_focus.as_ref()
                    && state.is_candidate_surface(&focus.surface_id)
                    && let Some(idx) = state.hit_test(focus.x, focus.y)
                {
                    state.pending_actions.push(OverlayAction::SelectCandidate(idx));
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpInputMethodV2, ()> for OverlayState {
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
                    caret.had_deactivate_in_batch = true;
                    caret.rect_updated_in_batch = false;
                }
            }
            zwp_input_method_v2::Event::Done => {
                let mut clear_caret_pointer = None;
                if let Some(caret) = state.caret.as_mut() {
                    let was_active = caret.active;
                    let had_deactivate = caret.had_deactivate_in_batch;
                    let rect_updated = caret.rect_updated_in_batch;
                    caret.had_deactivate_in_batch = false;
                    caret.rect_updated_in_batch = false;
                    caret.active = caret.pending_active;
                    if caret.active {
                        if had_deactivate && !rect_updated {
                            caret.rect = None;
                        }
                        state.deactivate_grace_until = None;
                    } else {
                        clear_caret_pointer = Some(caret.surface.id());
                        if was_active && caret.content != CaretContent::Hidden {
                            state.deactivate_grace_until = Some(Instant::now() + DEACTIVATE_GRACE);
                        } else if state.deactivate_grace_until.is_none() {
                            caret.rect = None;
                        }
                    }
                }
                if let Some(surface_id) = clear_caret_pointer
                    && state
                        .pointer_focus
                        .as_ref()
                        .is_some_and(|f| f.surface_id == surface_id)
                {
                    state.pointer_focus = None;
                    state.hovered_candidate = None;
                }
            }
            zwp_input_method_v2::Event::Unavailable => {
                if let Some(caret) = state.caret.take() {
                    if state
                        .pointer_focus
                        .as_ref()
                        .is_some_and(|f| f.surface_id == caret.surface.id())
                    {
                        state.pointer_focus = None;
                        state.hovered_candidate = None;
                    } else if caret.content == CaretContent::Candidate {
                        state.hovered_candidate = None;
                    }
                    caret.destroy();
                }
                state.deactivate_grace_until = None;
                if state.layer.is_none() {
                    state.hide_at = None;
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpInputPopupSurfaceV2, ()> for OverlayState {
    fn event(
        state: &mut Self,
        _proxy: &ZwpInputPopupSurfaceV2,
        event: zwp_input_popup_surface_v2::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let zwp_input_popup_surface_v2::Event::TextInputRectangle {
            x,
            y,
            width,
            height,
        } = event
            && let Some(caret) = state.caret.as_mut()
        {
            caret.rect = Some((x, y, width, height));
            caret.rect_updated_in_batch = true;
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, LayerRole> for OverlayState {
    fn event(
        state: &mut Self,
        proxy: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        role: &LayerRole,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match (*role, event) {
            (
                LayerRole::Probe,
                zwlr_layer_surface_v1::Event::Configure {
                    serial,
                    width,
                    height,
                },
            ) => {
                proxy.ack_configure(serial);
                if let Some(probe) = state.probe.as_mut() {
                    probe.configured_size = Some((width as i32, height as i32));
                }
            }
            (
                LayerRole::Overlay,
                zwlr_layer_surface_v1::Event::Configure {
                    serial,
                    width,
                    height,
                },
            ) => {
                let mut should_attach = None;
                let mut mapped_commit = false;
                if let Some(layer) = state.layer.as_mut()
                    && layer.layer_surface.id() == proxy.id()
                {
                    layer.layer_surface.ack_configure(serial);
                    let (pending_w, pending_h) = layer.pending_size;
                    let cfg_w = width as i32;
                    let cfg_h = height as i32;
                    match layer.phase {
                        LayerPhase::AwaitingConfigure(pending_content) => {
                            let size_matches = (width == 0 || cfg_w == pending_w)
                                && (height == 0 || cfg_h == pending_h);
                            let is_stale_prev = !size_matches
                                && layer.configured_size == Some((cfg_w, cfg_h));
                            if !is_stale_prev {
                                let resolved = (
                                    if width == 0 { pending_w } else { cfg_w },
                                    if height == 0 { pending_h } else { cfg_h },
                                );
                                layer.configured_size = Some(resolved);
                                layer.phase = LayerPhase::Mapped;
                                should_attach = Some((layer.surface.clone(), pending_content));
                            }
                        }
                        LayerPhase::Mapped => {
                            if width > 0 && height > 0 {
                                layer.configured_size = Some((cfg_w, cfg_h));
                            }
                            mapped_commit = true;
                        }
                    }
                }
                if let Some((surface, content)) = should_attach {
                    match content {
                        LayerContent::ModePill(kind) => {
                            state.attach_pill_and_commit(&surface, kind);
                        }
                        LayerContent::Candidate => {
                            state.attach_candidate_and_commit(&surface);
                        }
                    }
                } else if mapped_commit
                    && let Some(layer) = state.layer.as_ref()
                {
                    layer.surface.commit();
                }
            }
            (LayerRole::Overlay, zwlr_layer_surface_v1::Event::Closed) => {
                let closed_content = state
                    .layer
                    .as_ref()
                    .filter(|l| l.layer_surface.id() == proxy.id())
                    .map(|l| l.content);
                if let Some(content) = closed_content {
                    state.hide_layer();
                    match content {
                        LayerContent::ModePill(_) => {
                            state.pill_anchor = None;
                            if state
                                .caret
                                .as_ref()
                                .is_none_or(|c| c.content == CaretContent::Hidden)
                            {
                                state.hide_at = None;
                            }
                        }
                        LayerContent::Candidate => {
                            state.session_anchor = None;
                            state.session_probed = false;
                            state.hit_rects.clear();
                            state.hovered_candidate = None;
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, ()> for OverlayState {
    fn event(
        state: &mut Self,
        proxy: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            if let Some(frame) = state.current_candidate_frame.as_mut()
                && frame.buffer.id() == proxy.id()
            {
                frame.released = true;
                return;
            }
            if let Some(pos) = state.retired_buffers.iter().position(|b| b.id() == proxy.id()) {
                let buf = state.retired_buffers.remove(pos);
                buf.destroy();
            }
        }
    }
}

delegate_noop!(OverlayState: ignore wl_compositor::WlCompositor);
delegate_noop!(OverlayState: ignore wl_surface::WlSurface);
delegate_noop!(OverlayState: ignore wl_region::WlRegion);
delegate_noop!(OverlayState: ignore wl_shm::WlShm);
delegate_noop!(OverlayState: ignore wl_shm_pool::WlShmPool);
delegate_noop!(OverlayState: ignore ZwpInputMethodManagerV2);
delegate_noop!(OverlayState: ignore ZwlrLayerShellV1);
delegate_noop!(OverlayState: ignore WpViewporter);
delegate_noop!(OverlayState: ignore WpViewport);

use std::fs::File;
use std::io::{self, ErrorKind, Write};
use std::os::fd::AsFd;

use rustix::fs::{MemfdFlags, memfd_create};
use wayland_client::QueueHandle;
use wayland_client::protocol::{wl_buffer, wl_shm, wl_shm_pool};

use crate::tray::BadgeKind;

use super::render::{
    PILL_LOGICAL_HEIGHT, PILL_LOGICAL_WIDTH, RenderedCandidateCard, render_pill_argb8888,
};
use super::OverlayState;

pub(super) struct PillBuffers {
    pool: wl_shm_pool::WlShmPool,
    vi: wl_buffer::WlBuffer,
    zh: wl_buffer::WlBuffer,
    en: wl_buffer::WlBuffer,
    pub(super) probe: wl_buffer::WlBuffer,
    pub(super) scale: i32,
}

impl PillBuffers {
    pub(super) fn allocate(
        shm: &wl_shm::WlShm,
        scale: i32,
        qh: &QueueHandle<OverlayState>,
    ) -> io::Result<Self> {
        let width = PILL_LOGICAL_WIDTH * scale;
        let height = PILL_LOGICAL_HEIGHT * scale;
        let stride = width * 4;
        let frame_bytes = stride * height;
        let probe_offset = frame_bytes * 3;
        let total_bytes = probe_offset + 4;

        let vi_bytes = render_pill_argb8888(BadgeKind::Vietnamese, width, height);
        let zh_bytes = render_pill_argb8888(BadgeKind::Chinese, width, height);
        let en_bytes = render_pill_argb8888(BadgeKind::English, width, height);
        let probe_bytes = [0u8; 4];

        let fd = memfd_create(c"wayland-vinput-overlay-pills", MemfdFlags::CLOEXEC)
            .map_err(|err| io::Error::from_raw_os_error(err.raw_os_error()))?;
        let mut file = File::from(fd);
        file.write_all(&vi_bytes)?;
        file.write_all(&zh_bytes)?;
        file.write_all(&en_bytes)?;
        file.write_all(&probe_bytes)?;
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
        let probe =
            pool.create_buffer(probe_offset, 1, 1, 4, wl_shm::Format::Argb8888, qh, ());

        Ok(Self {
            pool,
            vi,
            zh,
            en,
            probe,
            scale,
        })
    }

    pub(super) fn buffer_for(&self, kind: BadgeKind) -> Option<&wl_buffer::WlBuffer> {
        match kind {
            BadgeKind::Vietnamese => Some(&self.vi),
            BadgeKind::Chinese => Some(&self.zh),
            BadgeKind::English => Some(&self.en),
            BadgeKind::Offline => None,
        }
    }

    pub(super) fn destroy(self) {
        self.vi.destroy();
        self.zh.destroy();
        self.en.destroy();
        self.probe.destroy();
        self.pool.destroy();
    }
}

pub(super) struct CandidateFrame {
    pub(super) buffer: wl_buffer::WlBuffer,
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) scale: i32,
    pub(super) attached: bool,
    pub(super) released: bool,
}

pub(super) fn create_shm_frame(
    shm: &wl_shm::WlShm,
    card: &RenderedCandidateCard,
    qh: &QueueHandle<OverlayState>,
) -> io::Result<CandidateFrame> {
    if card.width <= 0 || card.height <= 0 || card.scale <= 0 {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "candidate card dimensions and scale must be positive",
        ));
    }
    let invalid_size = || {
        io::Error::new(
            ErrorKind::InvalidInput,
            "candidate card buffer dimensions overflowed",
        )
    };
    let buf_w = card.width.checked_mul(card.scale).ok_or_else(invalid_size)?;
    let buf_h = card.height.checked_mul(card.scale).ok_or_else(invalid_size)?;
    let stride = buf_w.checked_mul(4).ok_or_else(invalid_size)?;
    let total_bytes = stride.checked_mul(buf_h).ok_or_else(invalid_size)?;
    if total_bytes <= 0 || card.pixels.len() != total_bytes as usize {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "candidate card pixel buffer length mismatch",
        ));
    }

    let fd = memfd_create(c"wayland-vinput-candidate-card", MemfdFlags::CLOEXEC)
        .map_err(|err| io::Error::from_raw_os_error(err.raw_os_error()))?;
    let mut file = File::from(fd);
    file.write_all(&card.pixels)?;
    file.flush()?;

    let pool = shm.create_pool(file.as_fd(), total_bytes, qh, ());
    let buffer = pool.create_buffer(0, buf_w, buf_h, stride, wl_shm::Format::Argb8888, qh, ());
    pool.destroy();

    Ok(CandidateFrame {
        buffer,
        width: card.width,
        height: card.height,
        scale: card.scale,
        attached: false,
        released: false,
    })
}

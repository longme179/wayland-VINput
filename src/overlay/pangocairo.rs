use std::ffi::{CStr, CString, c_char, c_double, c_int, c_void};
use std::mem::{size_of, transmute_copy};
use std::sync::OnceLock;

const CAIRO_FORMAT_ARGB32: c_int = 0;
const CAIRO_STATUS_SUCCESS: c_int = 0;
const CAIRO_OPERATOR_CLEAR: c_int = 0;
const CAIRO_OPERATOR_OVER: c_int = 2;
const PANGO_SCALE: f64 = 1024.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum EllipsizeMode {
    None = 0,
    Start = 1,
    End = 3,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Rgba {
    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Self {
            r: r as f64 / 255.0,
            g: g as f64 / 255.0,
            b: b as f64 / 255.0,
            a: 1.0,
        }
    }

    pub const fn from_rgba(r: u8, g: u8, b: u8, a: f64) -> Self {
        Self {
            r: r as f64 / 255.0,
            g: g as f64 / 255.0,
            b: b as f64 / 255.0,
            a,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct PangoRect {
    pub x: c_int,
    pub y: c_int,
    pub width: c_int,
    pub height: c_int,
}

#[derive(Debug, Clone, Copy)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct TextDraw<'a> {
    pub text: &'a str,
    pub font: &'a str,
    pub x: f64,
    pub y: f64,
    pub max_width: Option<f64>,
    pub ellipsize: EllipsizeMode,
    pub color: Rgba,
}

struct PangoCairoApi {
    cairo_image_surface_create: unsafe extern "C" fn(c_int, c_int, c_int) -> *mut c_void,
    cairo_surface_status: unsafe extern "C" fn(*mut c_void) -> c_int,
    cairo_surface_destroy: unsafe extern "C" fn(*mut c_void),
    cairo_surface_flush: unsafe extern "C" fn(*mut c_void),
    cairo_image_surface_get_data: unsafe extern "C" fn(*mut c_void) -> *mut u8,
    cairo_image_surface_get_stride: unsafe extern "C" fn(*mut c_void) -> c_int,
    cairo_create: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    cairo_destroy: unsafe extern "C" fn(*mut c_void),
    cairo_status: unsafe extern "C" fn(*mut c_void) -> c_int,
    cairo_scale: unsafe extern "C" fn(*mut c_void, c_double, c_double),
    cairo_set_operator: unsafe extern "C" fn(*mut c_void, c_int),
    cairo_set_source_rgba: unsafe extern "C" fn(*mut c_void, c_double, c_double, c_double, c_double),
    cairo_paint: unsafe extern "C" fn(*mut c_void),
    cairo_new_path: unsafe extern "C" fn(*mut c_void),
    cairo_arc:
        unsafe extern "C" fn(*mut c_void, c_double, c_double, c_double, c_double, c_double),
    cairo_close_path: unsafe extern "C" fn(*mut c_void),
    cairo_fill: unsafe extern "C" fn(*mut c_void),
    cairo_stroke: unsafe extern "C" fn(*mut c_void),
    cairo_set_line_width: unsafe extern "C" fn(*mut c_void, c_double),
    cairo_move_to: unsafe extern "C" fn(*mut c_void, c_double, c_double),
    pango_font_description_from_string: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    pango_font_description_free: unsafe extern "C" fn(*mut c_void),
    pango_layout_set_font_description: unsafe extern "C" fn(*mut c_void, *const c_void),
    pango_layout_set_text: unsafe extern "C" fn(*mut c_void, *const c_char, c_int),
    pango_layout_set_ellipsize: unsafe extern "C" fn(*mut c_void, c_int),
    pango_layout_set_width: unsafe extern "C" fn(*mut c_void, c_int),
    pango_layout_set_single_paragraph_mode: unsafe extern "C" fn(*mut c_void, c_int),
    pango_layout_get_pixel_size: unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int),
    pango_layout_get_pixel_extents: unsafe extern "C" fn(*mut c_void, *mut PangoRect, *mut PangoRect),
    pango_cairo_create_layout: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    pango_cairo_update_layout: unsafe extern "C" fn(*mut c_void, *mut c_void),
    pango_cairo_show_layout: unsafe extern "C" fn(*mut c_void, *mut c_void),
    g_object_unref: unsafe extern "C" fn(*mut c_void),
}

static PANGO_CAIRO_API: OnceLock<Option<PangoCairoApi>> = OnceLock::new();

unsafe fn load_sym<T: Copy>(handle: *mut c_void, name: &CStr) -> Option<T> {
    if size_of::<T>() != size_of::<*mut c_void>() {
        return None;
    }
    let ptr = unsafe { libc::dlsym(handle, name.as_ptr()) };
    if ptr.is_null() {
        None
    } else {
        Some(unsafe { transmute_copy::<*mut c_void, T>(&ptr) })
    }
}

struct OpenedLib(*mut c_void);

impl OpenedLib {
    fn open(name: &CStr) -> Option<Self> {
        let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
        if handle.is_null() {
            None
        } else {
            Some(Self(handle))
        }
    }

    fn ptr(&self) -> *mut c_void {
        self.0
    }

    fn leak(self) {
        std::mem::forget(self);
    }
}

impl Drop for OpenedLib {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                libc::dlclose(self.0);
            }
        }
    }
}

fn load_api() -> Option<PangoCairoApi> {
    let cairo = OpenedLib::open(c"libcairo.so.2")?;
    let pango = OpenedLib::open(c"libpango-1.0.so.0")?;
    let pangocairo = OpenedLib::open(c"libpangocairo-1.0.so.0")?;
    let gobject = OpenedLib::open(c"libgobject-2.0.so.0")?;

    let api = unsafe {
        PangoCairoApi {
            cairo_image_surface_create: load_sym(cairo.ptr(), c"cairo_image_surface_create")?,
            cairo_surface_status: load_sym(cairo.ptr(), c"cairo_surface_status")?,
            cairo_surface_destroy: load_sym(cairo.ptr(), c"cairo_surface_destroy")?,
            cairo_surface_flush: load_sym(cairo.ptr(), c"cairo_surface_flush")?,
            cairo_image_surface_get_data: load_sym(cairo.ptr(), c"cairo_image_surface_get_data")?,
            cairo_image_surface_get_stride: load_sym(
                cairo.ptr(),
                c"cairo_image_surface_get_stride",
            )?,
            cairo_create: load_sym(cairo.ptr(), c"cairo_create")?,
            cairo_destroy: load_sym(cairo.ptr(), c"cairo_destroy")?,
            cairo_status: load_sym(cairo.ptr(), c"cairo_status")?,
            cairo_scale: load_sym(cairo.ptr(), c"cairo_scale")?,
            cairo_set_operator: load_sym(cairo.ptr(), c"cairo_set_operator")?,
            cairo_set_source_rgba: load_sym(cairo.ptr(), c"cairo_set_source_rgba")?,
            cairo_paint: load_sym(cairo.ptr(), c"cairo_paint")?,
            cairo_new_path: load_sym(cairo.ptr(), c"cairo_new_path")?,
            cairo_arc: load_sym(cairo.ptr(), c"cairo_arc")?,
            cairo_close_path: load_sym(cairo.ptr(), c"cairo_close_path")?,
            cairo_fill: load_sym(cairo.ptr(), c"cairo_fill")?,
            cairo_stroke: load_sym(cairo.ptr(), c"cairo_stroke")?,
            cairo_set_line_width: load_sym(cairo.ptr(), c"cairo_set_line_width")?,
            cairo_move_to: load_sym(cairo.ptr(), c"cairo_move_to")?,
            pango_font_description_from_string: load_sym(
                pango.ptr(),
                c"pango_font_description_from_string",
            )?,
            pango_font_description_free: load_sym(pango.ptr(), c"pango_font_description_free")?,
            pango_layout_set_font_description: load_sym(
                pango.ptr(),
                c"pango_layout_set_font_description",
            )?,
            pango_layout_set_text: load_sym(pango.ptr(), c"pango_layout_set_text")?,
            pango_layout_set_ellipsize: load_sym(pango.ptr(), c"pango_layout_set_ellipsize")?,
            pango_layout_set_width: load_sym(pango.ptr(), c"pango_layout_set_width")?,
            pango_layout_set_single_paragraph_mode: load_sym(
                pango.ptr(),
                c"pango_layout_set_single_paragraph_mode",
            )?,
            pango_layout_get_pixel_size: load_sym(pango.ptr(), c"pango_layout_get_pixel_size")?,
            pango_layout_get_pixel_extents: load_sym(
                pango.ptr(),
                c"pango_layout_get_pixel_extents",
            )?,
            pango_cairo_create_layout: load_sym(pangocairo.ptr(), c"pango_cairo_create_layout")?,
            pango_cairo_update_layout: load_sym(pangocairo.ptr(), c"pango_cairo_update_layout")?,
            pango_cairo_show_layout: load_sym(pangocairo.ptr(), c"pango_cairo_show_layout")?,
            g_object_unref: load_sym(gobject.ptr(), c"g_object_unref")?,
        }
    };

    cairo.leak();
    pango.leak();
    pangocairo.leak();
    gobject.leak();
    Some(api)
}

fn api() -> Option<&'static PangoCairoApi> {
    PANGO_CAIRO_API.get_or_init(load_api).as_ref()
}

struct PangoLayoutGuard {
    api: &'static PangoCairoApi,
    ptr: *mut c_void,
}

impl Drop for PangoLayoutGuard {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                (self.api.g_object_unref)(self.ptr);
            }
        }
    }
}

pub struct CairoSurface {
    api: &'static PangoCairoApi,
    surface: *mut c_void,
    cr: *mut c_void,
    width_px: i32,
    height_px: i32,
}

impl CairoSurface {
    pub fn new_argb32(logical_w: i32, logical_h: i32, scale: i32) -> Option<Self> {
        if logical_w <= 0 || logical_h <= 0 || scale <= 0 {
            return None;
        }
        let width_px = logical_w.checked_mul(scale)?;
        let height_px = logical_h.checked_mul(scale)?;
        let api = api()?;

        let surface =
            unsafe { (api.cairo_image_surface_create)(CAIRO_FORMAT_ARGB32, width_px, height_px) };
        if surface.is_null() {
            return None;
        }
        if unsafe { (api.cairo_surface_status)(surface) } != CAIRO_STATUS_SUCCESS {
            unsafe {
                (api.cairo_surface_destroy)(surface);
            }
            return None;
        }

        let cr = unsafe { (api.cairo_create)(surface) };
        if cr.is_null() || unsafe { (api.cairo_status)(cr) } != CAIRO_STATUS_SUCCESS {
            if !cr.is_null() {
                unsafe {
                    (api.cairo_destroy)(cr);
                }
            }
            unsafe {
                (api.cairo_surface_destroy)(surface);
            }
            return None;
        }

        unsafe {
            (api.cairo_set_operator)(cr, CAIRO_OPERATOR_CLEAR);
            (api.cairo_paint)(cr);
            (api.cairo_set_operator)(cr, CAIRO_OPERATOR_OVER);
            (api.cairo_scale)(cr, scale as f64, scale as f64);
        }

        Some(Self {
            api,
            surface,
            cr,
            width_px,
            height_px,
        })
    }

    fn rounded_rect_path(&self, rect: Rect, radius: f64) {
        let r = radius.clamp(0.0, (rect.w * 0.5).min(rect.h * 0.5));
        let pi = std::f64::consts::PI;
        let half_pi = std::f64::consts::FRAC_PI_2;
        unsafe {
            (self.api.cairo_new_path)(self.cr);
            (self.api.cairo_arc)(
                self.cr,
                rect.x + rect.w - r,
                rect.y + r,
                r,
                -half_pi,
                0.0,
            );
            (self.api.cairo_arc)(
                self.cr,
                rect.x + rect.w - r,
                rect.y + rect.h - r,
                r,
                0.0,
                half_pi,
            );
            (self.api.cairo_arc)(self.cr, rect.x + r, rect.y + rect.h - r, r, half_pi, pi);
            (self.api.cairo_arc)(self.cr, rect.x + r, rect.y + r, r, pi, pi + half_pi);
            (self.api.cairo_close_path)(self.cr);
        }
    }

    pub fn fill_rounded_rect(&mut self, rect: Rect, radius: f64, color: Rgba) {
        if rect.w <= 0.0 || rect.h <= 0.0 {
            return;
        }
        self.rounded_rect_path(rect, radius);
        unsafe {
            (self.api.cairo_set_source_rgba)(self.cr, color.r, color.g, color.b, color.a);
            (self.api.cairo_fill)(self.cr);
        }
    }

    pub fn stroke_rounded_rect(&mut self, rect: Rect, radius: f64, line_width: f64, color: Rgba) {
        if rect.w <= 0.0 || rect.h <= 0.0 || line_width <= 0.0 {
            return;
        }
        self.rounded_rect_path(rect, radius);
        unsafe {
            (self.api.cairo_set_line_width)(self.cr, line_width);
            (self.api.cairo_set_source_rgba)(self.cr, color.r, color.g, color.b, color.a);
            (self.api.cairo_stroke)(self.cr);
        }
    }

    fn build_layout(
        &self,
        text: &str,
        font: &str,
        max_width: Option<f64>,
        ellipsize: EllipsizeMode,
    ) -> Option<PangoLayoutGuard> {
        let c_font = CString::new(font).ok()?;
        let layout_ptr = unsafe { (self.api.pango_cairo_create_layout)(self.cr) };
        if layout_ptr.is_null() {
            return None;
        }
        let guard = PangoLayoutGuard {
            api: self.api,
            ptr: layout_ptr,
        };

        let font_desc =
            unsafe { (self.api.pango_font_description_from_string)(c_font.as_ptr()) };
        if !font_desc.is_null() {
            unsafe {
                (self.api.pango_layout_set_font_description)(guard.ptr, font_desc);
                (self.api.pango_font_description_free)(font_desc);
            }
        }

        let (text_ptr, len) = if text.is_empty() {
            (c"".as_ptr(), 0)
        } else {
            (
                text.as_ptr().cast::<c_char>(),
                text.len().min(c_int::MAX as usize) as c_int,
            )
        };
        unsafe {
            (self.api.pango_layout_set_single_paragraph_mode)(guard.ptr, 1);
            match max_width {
                Some(limit) if limit > 0.0 => {
                    let pango_w = (limit * PANGO_SCALE).round().clamp(1.0, c_int::MAX as f64)
                        as c_int;
                    (self.api.pango_layout_set_width)(guard.ptr, pango_w);
                    (self.api.pango_layout_set_ellipsize)(guard.ptr, ellipsize as c_int);
                }
                _ => {
                    (self.api.pango_layout_set_width)(guard.ptr, -1);
                    (self.api.pango_layout_set_ellipsize)(guard.ptr, EllipsizeMode::None as c_int);
                }
            }
            (self.api.pango_layout_set_text)(guard.ptr, text_ptr, len);
            (self.api.pango_cairo_update_layout)(self.cr, guard.ptr);
        }

        Some(guard)
    }

    pub fn measure_text(
        &mut self,
        text: &str,
        font: &str,
        max_width: Option<f64>,
        ellipsize: EllipsizeMode,
    ) -> (f64, f64) {
        let Some(layout) = self.build_layout(text, font, max_width, ellipsize) else {
            return (0.0, 0.0);
        };
        let mut w: c_int = 0;
        let mut h: c_int = 0;
        unsafe {
            (self.api.pango_layout_get_pixel_size)(layout.ptr, &mut w, &mut h);
        }
        (w.max(0) as f64, h.max(0) as f64)
    }

    pub fn measure_text_extents(
        &mut self,
        text: &str,
        font: &str,
        max_width: Option<f64>,
        ellipsize: EllipsizeMode,
    ) -> (PangoRect, PangoRect) {
        let Some(layout) = self.build_layout(text, font, max_width, ellipsize) else {
            return (PangoRect::default(), PangoRect::default());
        };
        let mut ink = PangoRect::default();
        let mut logical = PangoRect::default();
        unsafe {
            (self.api.pango_layout_get_pixel_extents)(layout.ptr, &mut ink, &mut logical);
        }
        (ink, logical)
    }

    pub fn draw_text_ellipsized(&mut self, draw: TextDraw<'_>) {
        let Some(layout) =
            self.build_layout(draw.text, draw.font, draw.max_width, draw.ellipsize)
        else {
            return;
        };
        unsafe {
            (self.api.cairo_set_source_rgba)(
                self.cr,
                draw.color.r,
                draw.color.g,
                draw.color.b,
                draw.color.a,
            );
            (self.api.cairo_move_to)(self.cr, draw.x, draw.y);
            (self.api.pango_cairo_show_layout)(self.cr, layout.ptr);
        }
    }

    pub fn into_bytes(self) -> Option<Vec<u8>> {
        unsafe {
            (self.api.cairo_surface_flush)(self.surface);
        }
        let surface_ok =
            unsafe { (self.api.cairo_surface_status)(self.surface) } == CAIRO_STATUS_SUCCESS;
        let cr_ok = unsafe { (self.api.cairo_status)(self.cr) } == CAIRO_STATUS_SUCCESS;
        if !surface_ok || !cr_ok {
            return None;
        }
        let data_ptr = unsafe { (self.api.cairo_image_surface_get_data)(self.surface) };
        let stride = unsafe { (self.api.cairo_image_surface_get_stride)(self.surface) };
        if data_ptr.is_null() || stride <= 0 {
            return None;
        }
        let row_bytes = (self.width_px as usize).checked_mul(4)?;
        let stride_usize = stride as usize;
        if stride_usize < row_bytes {
            return None;
        }
        let height_usize = self.height_px as usize;
        let total_src = stride_usize.checked_mul(height_usize)?;
        let total_out = row_bytes.checked_mul(height_usize)?;
        let src = unsafe { std::slice::from_raw_parts(data_ptr, total_src) };
        let mut out = Vec::with_capacity(total_out);
        for row in 0..height_usize {
            let start = row * stride_usize;
            out.extend_from_slice(&src[start..start + row_bytes]);
        }
        Some(out)
    }
}

impl Drop for CairoSurface {
    fn drop(&mut self) {
        unsafe {
            (self.api.cairo_destroy)(self.cr);
            (self.api.cairo_surface_destroy)(self.surface);
        }
    }
}

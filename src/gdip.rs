// Thin, safe-ish wrappers around the GDI+ flat API (anti-aliased drawing, PNG load/save), which ships with Windows.

#![allow(dead_code)]

use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

use windows_sys::Win32::Graphics::GdiPlus::*;

use crate::util::{wide, wide_path};

const PARGB: i32 = 0x000E200B; // PixelFormat32bppPARGB
const PNG_ENCODER: windows_sys::core::GUID = windows_sys::core::GUID::from_u128(0x557cf406_1a04_11d3_9a73_0000f81ef32e);

static STARTED: OnceLock<usize> = OnceLock::new();

/// Starts GDI+ once per process, without its background thread.
pub fn startup() {
    STARTED.get_or_init(|| unsafe {
        let input = GdiplusStartupInput { GdiplusVersion: 1, DebugEventCallback: 0, SuppressBackgroundThread: 1, SuppressExternalCodecs: 1 };
        let mut output = GdiplusStartupOutput::default();
        let mut token = 0usize;
        GdiplusStartup(&mut token, &input, &mut output);
        if output.NotificationHook != 0 {
            let hook: extern "system" fn(*mut usize) -> Status = std::mem::transmute(output.NotificationHook);
            let mut hook_token = 0usize;
            hook(&mut hook_token);
        }
        token
    });
}

pub const fn argb(a: u8, r: u8, g: u8, b: u8) -> u32 {
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | b as u32
}

pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    argb(255, r, g, b)
}

/// Premultiplied BGRA pixels, top-down, that GDI+ can draw into and UpdateLayeredWindow can show.
pub struct Canvas {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u8>,
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Canvas {
        Canvas { w, h, px: vec![0u8; (w * h * 4) as usize] }
    }

    /// Draws with GDI+ straight into the pixels.
    pub fn draw<R>(&mut self, f: impl FnOnce(&Graphics) -> R) -> R {
        unsafe {
            let mut bmp: *mut GpBitmap = null_mut();
            GdipCreateBitmapFromScan0(self.w, self.h, self.w * 4, PARGB, self.px.as_mut_ptr(), &mut bmp);
            let mut g: *mut GpGraphics = null_mut();
            GdipGetImageGraphicsContext(bmp as *mut GpImage, &mut g);
            let graphics = Graphics(g);
            let r = f(&graphics);
            drop(graphics);
            GdipDisposeImage(bmp as *mut GpImage);
            r
        }
    }

    /// A GDI+ copy, for drawing this canvas onto another one or saving it.
    pub fn to_bitmap(&self) -> Bitmap {
        let b = Bitmap::new(self.w, self.h);
        unsafe {
            let rect = Rect { X: 0, Y: 0, Width: self.w, Height: self.h };
            let mut data = BitmapData::default();
            GdipBitmapLockBits(b.0, &rect, 2 /* write */, PARGB, &mut data);
            for y in 0..self.h as usize {
                let src = &self.px[y * self.w as usize * 4..(y + 1) * self.w as usize * 4];
                let dst = (data.Scan0 as *mut u8).offset(y as isize * data.Stride as isize);
                std::ptr::copy_nonoverlapping(src.as_ptr(), dst, src.len());
            }
            GdipBitmapUnlockBits(b.0, &mut data);
        }
        b
    }

    pub fn save_png(&self, path: &Path) -> bool {
        self.to_bitmap().save_png(path)
    }
}

pub struct Bitmap(pub *mut GpBitmap);

impl Bitmap {
    pub fn new(w: i32, h: i32) -> Bitmap {
        let mut bmp: *mut GpBitmap = null_mut();
        unsafe {
            GdipCreateBitmapFromScan0(w, h, 0, PARGB, null(), &mut bmp);
        }
        Bitmap(bmp)
    }

    /// Loads a picture (PNG, JPEG...) into memory; the file is not kept open.
    pub fn load(path: &Path) -> Option<Bitmap> {
        unsafe {
            let wp = wide_path(path);
            let mut file_bmp: *mut GpBitmap = null_mut();
            if GdipCreateBitmapFromFile(wp.as_ptr(), &mut file_bmp) != Ok || file_bmp.is_null() {
                return None;
            }
            let (mut w, mut h) = (0u32, 0u32);
            GdipGetImageWidth(file_bmp as *mut GpImage, &mut w);
            GdipGetImageHeight(file_bmp as *mut GpImage, &mut h);
            if w == 0 || h == 0 || w > 4096 || h > 4096 {
                GdipDisposeImage(file_bmp as *mut GpImage);
                return None;
            }
            let copy = Bitmap::new(w as i32, h as i32);
            let g = copy.graphics();
            GdipDrawImageRectI(g.0, file_bmp as *mut GpImage, 0, 0, w as i32, h as i32);
            drop(g);
            GdipDisposeImage(file_bmp as *mut GpImage);
            Some(copy)
        }
    }

    pub fn width(&self) -> i32 {
        let mut w = 0u32;
        unsafe {
            GdipGetImageWidth(self.0 as *mut GpImage, &mut w);
        }
        w as i32
    }

    pub fn height(&self) -> i32 {
        let mut h = 0u32;
        unsafe {
            GdipGetImageHeight(self.0 as *mut GpImage, &mut h);
        }
        h as i32
    }

    pub fn graphics(&self) -> Graphics {
        let mut g: *mut GpGraphics = null_mut();
        unsafe {
            GdipGetImageGraphicsContext(self.0 as *mut GpImage, &mut g);
        }
        Graphics(g)
    }

    pub fn save_png(&self, path: &Path) -> bool {
        let wp = wide_path(path);
        unsafe { GdipSaveImageToFile(self.0 as *mut GpImage, wp.as_ptr(), &PNG_ENCODER, null()) == Ok }
    }

    pub fn image(&self) -> *mut GpImage {
        self.0 as *mut GpImage
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                GdipDisposeImage(self.0 as *mut GpImage);
            }
        }
    }
}

unsafe impl Send for Bitmap {}

pub struct Graphics(pub *mut GpGraphics);

impl Drop for Graphics {
    fn drop(&mut self) {
        unsafe {
            GdipDeleteGraphics(self.0);
        }
    }
}

struct Brush(*mut GpBrush);

impl Drop for Brush {
    fn drop(&mut self) {
        unsafe {
            GdipDeleteBrush(self.0);
        }
    }
}

fn solid(color: u32) -> Brush {
    let mut b: *mut GpSolidFill = null_mut();
    unsafe {
        GdipCreateSolidFill(color, &mut b);
    }
    Brush(b as *mut GpBrush)
}

pub struct Pen(*mut GpPen);

impl Pen {
    pub fn new(color: u32, width: f32) -> Pen {
        let mut p: *mut GpPen = null_mut();
        unsafe {
            GdipCreatePen1(color, width, UnitPixel, &mut p);
        }
        Pen(p)
    }

    pub fn caps(&self, start_round: bool, end_round: bool) {
        unsafe {
            GdipSetPenStartCap(self.0, if start_round { LineCapRound } else { LineCapFlat });
            GdipSetPenEndCap(self.0, if end_round { LineCapRound } else { LineCapFlat });
        }
    }
}

impl Drop for Pen {
    fn drop(&mut self) {
        unsafe {
            GdipDeletePen(self.0);
        }
    }
}

pub struct PathF(*mut GpPath);

impl PathF {
    /// A rectangle with rounded corners.
    pub fn rounded(x: f32, y: f32, w: f32, h: f32, radius: f32) -> PathF {
        let d = (radius * 2.0).min(w.min(h));
        let mut p: *mut GpPath = null_mut();
        unsafe {
            GdipCreatePath(0, &mut p);
            GdipAddPathArc(p, x, y, d, d, 180.0, 90.0);
            GdipAddPathArc(p, x + w - d, y, d, d, 270.0, 90.0);
            GdipAddPathArc(p, x + w - d, y + h - d, d, d, 0.0, 90.0);
            GdipAddPathArc(p, x, y + h - d, d, d, 90.0, 90.0);
            GdipClosePathFigure(p);
        }
        PathF(p)
    }
}

impl Drop for PathF {
    fn drop(&mut self) {
        unsafe {
            GdipDeletePath(self.0);
        }
    }
}

impl Graphics {
    /// Anti-aliased, high quality, as RingArt.Prepare in 1.x.
    pub fn prepare(&self) {
        unsafe {
            GdipSetSmoothingMode(self.0, SmoothingModeAntiAlias);
            GdipSetPixelOffsetMode(self.0, PixelOffsetModeHighQuality);
            GdipSetInterpolationMode(self.0, InterpolationModeHighQualityBicubic);
            GdipSetCompositingQuality(self.0, CompositingQualityHighQuality);
        }
    }

    pub fn nearest(&self) {
        unsafe {
            GdipSetInterpolationMode(self.0, InterpolationModeNearestNeighbor);
            GdipSetPixelOffsetMode(self.0, PixelOffsetModeHalf);
        }
    }

    pub fn clear(&self, color: u32) {
        unsafe {
            GdipGraphicsClear(self.0, color);
        }
    }

    pub fn fill_ellipse(&self, color: u32, x: f32, y: f32, w: f32, h: f32) {
        let b = solid(color);
        unsafe {
            GdipFillEllipse(self.0, b.0, x, y, w, h);
        }
    }

    pub fn fill_rect(&self, color: u32, x: f32, y: f32, w: f32, h: f32) {
        let b = solid(color);
        unsafe {
            GdipFillRectangle(self.0, b.0, x, y, w, h);
        }
    }

    pub fn fill_path(&self, color: u32, path: &PathF) {
        let b = solid(color);
        unsafe {
            GdipFillPath(self.0, b.0, path.0);
        }
    }

    pub fn draw_ellipse(&self, pen: &Pen, x: f32, y: f32, w: f32, h: f32) {
        unsafe {
            GdipDrawEllipse(self.0, pen.0, x, y, w, h);
        }
    }

    pub fn draw_line(&self, pen: &Pen, x1: f32, y1: f32, x2: f32, y2: f32) {
        unsafe {
            GdipDrawLine(self.0, pen.0, x1, y1, x2, y2);
        }
    }

    pub fn draw_arc(&self, pen: &Pen, x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32) {
        unsafe {
            GdipDrawArc(self.0, pen.0, x, y, w, h, start, sweep);
        }
    }

    /// Draws a picture stretched into a rectangle; `matrix` recolours it (greyscale, fade).
    pub fn draw_image(&self, image: &Bitmap, x: i32, y: i32, w: i32, h: i32, matrix: Option<&[f32; 25]>, flip_edges: bool) {
        unsafe {
            let mut attr: *mut GpImageAttributes = null_mut();
            GdipCreateImageAttributes(&mut attr);
            if flip_edges {
                GdipSetImageAttributesWrapMode(attr, WrapModeTileFlipXY, 0, 0);
            }
            if let Some(m) = matrix {
                let cm = ColorMatrix { m: *m };
                GdipSetImageAttributesColorMatrix(attr, ColorAdjustTypeDefault, 1, &cm, null(), ColorMatrixFlagsDefault);
            }
            GdipDrawImageRectRectI(self.0, image.image(), x, y, w, h, 0, 0, image.width(), image.height(), UnitPixel, attr, 0, null_mut());
            GdipDisposeImageAttributes(attr);
        }
    }

    /// Fills an ellipse with a picture, the picture's top-left corner at (ox, oy).
    pub fn fill_ellipse_with(&self, image: &Bitmap, ox: f32, oy: f32, x: f32, y: f32, w: f32, h: f32) {
        unsafe {
            let mut tex: *mut GpTexture = null_mut();
            GdipCreateTexture(image.image(), WrapModeClamp, &mut tex);
            GdipTranslateTextureTransform(tex, ox, oy, 0);
            GdipFillEllipse(self.0, tex as *mut GpBrush, x, y, w, h);
            GdipDeleteBrush(tex as *mut GpBrush);
        }
    }

    /// Centered text in a box (only the test sheet uses it).
    pub fn text(&self, text: &str, x: f32, y: f32, w: f32, h: f32, size: f32, color: u32) {
        unsafe {
            let family_name = wide("Segoe UI");
            let mut family: *mut GpFontFamily = null_mut();
            GdipCreateFontFamilyFromName(family_name.as_ptr(), null_mut(), &mut family);
            let mut font: *mut GpFont = null_mut();
            GdipCreateFont(family, size, FontStyleRegular, UnitPoint, &mut font);
            let mut format: *mut GpStringFormat = null_mut();
            GdipCreateStringFormat(0, 0, &mut format);
            GdipSetStringFormatAlign(format, StringAlignmentCenter);
            GdipSetTextRenderingHint(self.0, TextRenderingHintClearTypeGridFit);
            let b = solid(color);
            let wt: Vec<u16> = text.encode_utf16().collect();
            let rect = RectF { X: x, Y: y, Width: w, Height: h };
            GdipDrawString(self.0, wt.as_ptr(), wt.len() as i32, font, &rect, format, b.0);
            GdipDeleteStringFormat(format);
            GdipDeleteFont(font);
            GdipDeleteFontFamily(family);
        }
    }

    pub fn draw_canvas(&self, canvas: &Canvas, x: i32, y: i32, w: i32, h: i32) {
        let b = canvas.to_bitmap();
        unsafe {
            GdipDrawImageRectI(self.0, b.image(), x, y, w, h);
        }
    }
}

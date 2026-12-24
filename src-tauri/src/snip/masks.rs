//! Lazy mask textures, aligned with the edited image (the selection, not the
//! entire virtual desktop). All strokes of one style share a GDI+ brush.
use super::*;

impl MaskEffect {
    pub(super) fn kind(self) -> &'static str {
        match self {
            Self::Mosaic => "mosaic",
            Self::Blur => "blur",
            Self::Solid => "solid",
        }
    }
}

#[derive(Default)]
pub(super) struct MaskSources {
    area: Option<RECT>,
    restore: Option<TexturePen>,
    blur: Option<TexturePen>,
    mosaic: Option<TexturePen>,
}

impl Overlay {
    pub(super) unsafe fn prepare_masks(&mut self, area: RECT, preview: bool) {
        if self.masks.area != Some(area) {
            self.masks = MaskSources {
                area: Some(area),
                ..Default::default()
            };
        }
        let mut blur = false;
        let mut mosaic = false;
        let mut erasing = false;
        for m in self.marks.iter().chain(&self.live) {
            match m {
                Mark::Mask(_, _, MaskEffect::Blur) => blur = true,
                Mark::Erase(..) => erasing = true,
                Mark::Mask(_, _, MaskEffect::Mosaic) => mosaic = true,
                _ => {}
            }
        }
        if !blur {
            self.masks.blur = None;
        }
        if !mosaic {
            self.masks.mosaic = None;
        }
        if !erasing {
            self.masks.restore = None;
        }
        if (!blur || self.masks.blur.is_some())
            && (!mosaic || self.masks.mosaic.is_some())
            && (!erasing || self.masks.restore.is_some())
        {
            return;
        }
        // A resizing selection changes every frame. Keep it covered until release.
        if preview && matches!(self.drag, Drag::Move { .. } | Drag::Resize { .. }) {
            return;
        }
        let (w, h) = (area.right - area.left, area.bottom - area.top);
        let Some(mut crop) = Surface::new(w, h) else {
            return;
        };
        if BitBlt(
            crop.dc,
            0,
            0,
            w,
            h,
            Some(self.src.dc),
            area.left,
            area.top,
            SRCCOPY,
        )
        .is_err()
        {
            return;
        }
        if let Some(ip) = self.inplace.as_ref().filter(|ip| ip.sel == area) {
            draw_inplace(
                crop.dc,
                0,
                0,
                ip,
                self.inplace_face,
                self.blur.as_ref(),
                (area.left, area.top),
            );
        }
        if !GdiFlush().as_bool() {
            return;
        }
        self.privacy
            .cover(crop.pixels_mut(), w, area.left, area.top);
        // Match lib/strokes.ts referenceSide, medium blur and mosaic.
        let side = if w.max(h) as f32 > 2.5 * w.min(h) as f32 {
            w.min(h)
        } else {
            w.max(h)
        } as f32;
        if blur && self.masks.blur.is_none() {
            self.masks.blur =
                blurred(&crop, (side / 80.).round().max(8.)).and_then(|b| TexturePen::new(b, area));
        }
        if mosaic && self.masks.mosaic.is_none() {
            if erasing && self.masks.restore.is_none() {
                let Some(mut raw) = Surface::new(w, h) else {
                    return;
                };
                raw.pixels_mut().copy_from_slice(crop.pixels());
                self.masks.restore = TexturePen::new(raw, area);
            }
            pixelate(&mut crop, (side / 65.).round().max(10.) as usize);
            self.masks.mosaic = TexturePen::new(crop, area);
        } else if erasing && self.masks.restore.is_none() {
            self.masks.restore = TexturePen::new(crop, area);
        }
    }
}

impl MaskSources {
    pub(super) fn can_restore(&self) -> bool {
        self.restore.is_some()
    }

    pub(super) unsafe fn stroke(&self, g: &Gfx, pts: &[P], width: f32, style: MaskEffect) {
        let texture = match style {
            MaskEffect::Solid => None,
            MaskEffect::Blur => self.blur.as_ref(),
            MaskEffect::Mosaic => self.mosaic.as_ref(),
        };
        if texture.is_some_and(|t| t.apply(g, pts, width)) {
            return;
        }
        // Never silently expose a region if a texture couldn't be made.
        g.lines(pts, 0xff141414, width);
    }
}

// Sample the centre of each cell before writing it, including partial edge cells.
// With an even cell size the centre lies between texels, as in the WebGL editor.
unsafe fn pixelate(src: &mut Surface, size: usize) {
    let (w, h) = (src.w as usize, src.h as usize);
    let pixels = src.pixels_mut().as_chunks_mut::<4>().0;
    for y in (0..h).step_by(size) {
        let y0 = (y + (size - 1) / 2).min(h - 1);
        let y1 = (y + size / 2).min(h - 1);
        for x in (0..w).step_by(size) {
            let x0 = (x + (size - 1) / 2).min(w - 1);
            let x1 = (x + size / 2).min(w - 1);
            let color = average4(
                pixels[y0 * w + x0],
                pixels[y0 * w + x1],
                pixels[y1 * w + x0],
                pixels[y1 * w + x1],
            );
            for row in y..(y + size).min(h) {
                pixels[row * w + x..row * w + (x + size).min(w)].fill(color);
            }
        }
    }
}

struct TexturePen {
    // The bitmap borrows the DIB pixels. Drop releases GDI+ before the surface.
    _source: Surface,
    bmp: *mut gp::GpBitmap,
    tex: *mut gp::GpTexture,
    pen: *mut gp::GpPen,
}

impl TexturePen {
    unsafe fn apply(&self, g: &Gfx, pts: &[P], width: f32) -> bool {
        gp::GdipSetPenWidth(self.pen, width) == gp::Ok && stroke_path(g, self.pen, pts)
    }
    unsafe fn new(source: Surface, area: RECT) -> Option<Self> {
        const PIXEL_FORMAT_32BPP_RGB: i32 = 0x0002_2009;
        let mut t = Self {
            _source: source,
            bmp: std::ptr::null_mut(),
            tex: std::ptr::null_mut(),
            pen: std::ptr::null_mut(),
        };
        let s = &t._source;
        if gp::GdipCreateBitmapFromScan0(
            s.w,
            s.h,
            s.w * 4,
            PIXEL_FORMAT_32BPP_RGB,
            Some(s.bits.cast_const()),
            &mut t.bmp,
        ) != gp::Ok
            || gp::GdipCreateTexture(t.bmp.cast(), gp::WrapModeClamp, &mut t.tex) != gp::Ok
            || gp::GdipTranslateTextureTransform(
                t.tex,
                area.left as f32,
                area.top as f32,
                gp::MatrixOrderAppend,
            ) != gp::Ok
            || gp::GdipCreatePen2(t.tex.cast(), 1., gp::UnitPixel, &mut t.pen) != gp::Ok
        {
            return None;
        }
        round_caps(t.pen);
        Some(t)
    }
}

impl Drop for TexturePen {
    fn drop(&mut self) {
        unsafe {
            if !self.pen.is_null() {
                gp::GdipDeletePen(self.pen);
            }
            if !self.tex.is_null() {
                gp::GdipDeleteBrush(self.tex.cast());
            }
            if !self.bmp.is_null() {
                gp::GdipDisposeImage(self.bmp.cast());
            }
        }
    }
}

/// Use the same antialiased texture strokes for dragging and for export.
/// Masks form the bottom layer. If all erasers come after all masks we can
/// simply paint the original back on the flattened image, including the ink.
/// Interleaved masks can also appear *after* an eraser. When that happens,
/// an erased part of the ink must reveal the finished mask underneath it.
pub(super) unsafe fn draw_marks<'a>(
    dc: HDC,
    ox: i32,
    oy: i32,
    clip: RECT,
    marks: impl Iterator<Item = &'a Mark> + Clone,
    masks: &MaskSources,
) -> bool {
    let (mut wiped, mut interleaved, mut ink) = (false, false, false);
    let (w, h) = (clip.right - clip.left, clip.bottom - clip.top);
    let local = RECT {
        left: clip.left - ox,
        top: clip.top - oy,
        right: clip.right - ox,
        bottom: clip.bottom - oy,
    };
    let graphics = || {
        let g = Gfx::new(dc);
        g.clip(local);
        g.translate(-(ox as f32), -(oy as f32));
        g
    };
    if marks.clone().next().is_none() {
        return true;
    }
    let mut g = graphics();
    for m in marks.clone() {
        match m {
            Mark::Pen(..) | Mark::Arrow(_) => ink = true,
            Mark::Erase(..) => wiped = true,
            Mark::Mask(..) => interleaved |= wiped,
        }
    }
    let mut complete = true;
    for m in marks.clone() {
        match m {
            Mark::Mask(pts, width, style) => masks.stroke(&g, pts, *width, *style),
            Mark::Erase(pts, width) if interleaved => {
                complete &= masks
                    .restore
                    .as_ref()
                    .is_some_and(|t| t.apply(&g, pts, *width));
            }
            _ => {}
        }
    }
    let mut under = None;
    if interleaved {
        if !ink {
            return complete;
        }
        drop(g);
        if let Some(layer) = Surface::new(w, h) {
            if BitBlt(
                layer.dc,
                0,
                0,
                w,
                h,
                Some(dc),
                local.left,
                local.top,
                SRCCOPY,
            )
            .is_ok()
                && GdiFlush().as_bool()
            {
                under = TexturePen::new(layer, clip);
            }
        }
        g = graphics();
    }
    let restore = if interleaved {
        under.as_ref()
    } else {
        masks.restore.as_ref()
    };
    for m in marks {
        match m {
            Mark::Pen(pts, width) => g.lines(pts, INK, *width),
            Mark::Arrow(arrow) => arrow.draw(&g, INK),
            Mark::Erase(pts, width) => {
                complete &= restore.is_some_and(|t| t.apply(&g, pts, *width))
            }
            Mark::Mask(..) => {}
        }
    }
    complete
}

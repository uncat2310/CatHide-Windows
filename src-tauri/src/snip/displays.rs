//! All geometry stays in physical, virtual-desktop pixels. DPI only sizes the UI.
use super::*;

#[derive(Clone, Copy, Debug)]
pub(super) struct Screen {
    pub rect: RECT,
    pub dpi: u32,
}

pub(super) unsafe extern "system" fn collect_monitor(
    handle: HMONITOR,
    _: HDC,
    r: *mut RECT,
    lp: LPARAM,
) -> BOOL {
    let (mut dpi, mut other) = (96, 96);
    if GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi, &mut other).is_err() || dpi == 0 {
        dpi = 96;
    }
    (&mut *(lp.0 as *mut Vec<Screen>)).push(Screen { rect: *r, dpi });
    true.into()
}

fn overlap(a: RECT, b: RECT) -> i64 {
    let width = (a.right.min(b.right) - a.left.max(b.left)).max(0);
    let height = (a.bottom.min(b.bottom) - a.top.max(b.top)).max(0);
    i64::from(width) * i64::from(height)
}

fn distance_sq(r: RECT, p: POINT) -> i64 {
    let q = clamp_point(p, &r);
    i64::from(q.x - p.x).pow(2) + i64::from(q.y - p.y).pow(2)
}

impl Screen {
    fn scale(self) -> f32 {
        // Leave room for six color rows and a compact toolbar even on a small portrait display.
        (self.dpi as f32 / 96.)
            .min((self.rect.right - self.rect.left) as f32 / 380.)
            .min((self.rect.bottom - self.rect.top) as f32 / 290.)
    }
}

impl Overlay {
    fn screen_for(&self, selection: Option<RECT>, cursor: POINT) -> Screen {
        // Prefer the centre. In a gap, anchor to the largest visible part, never to the
        // virtual bounding box. The tie break is stable even as the mouse heads to a menu.
        let center = selection.map_or(cursor, |r| POINT {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        });
        if let Some(s) = self.monitors.iter().find(|s| contains(&s.rect, center)) {
            return *s;
        }
        self.monitors
            .iter()
            .max_by_key(|s| {
                (
                    selection.map_or(0, |r| overlap(s.rect, r)),
                    -distance_sq(s.rect, center),
                )
            })
            .copied()
            .unwrap_or(Screen {
                rect: self.bounds(),
                dpi: 96,
            })
    }

    pub(super) fn monitor_of(&self, p: POINT) -> RECT {
        self.screen_for(None, p).rect
    }

    pub(super) fn ui_screen(&self) -> RECT {
        self.screen_for(self.sel, self.mouse).rect
    }

    pub(super) fn sync_scale(&mut self) {
        let scale = self.screen_for(self.sel, self.mouse).scale();
        if self.marks.is_empty() && self.live.is_none() && self.ink_scale != scale {
            self.ink_scale = scale;
            self.blur = None;
        }
        if self.scale == scale {
            return;
        }
        self.scale = scale;
        self.glass_cache.clear();
        self.seg_x = (f32::NAN, 0.);
        self.tip = None;
        self.hovered = None;
        unsafe {
            let font = CreateFontW(
                -(12.0 * scale).round() as i32,
                0,
                0,
                0,
                600,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                w!("Microsoft YaHei UI"),
            );
            let icons = icon_font(scale);
            for (current, new) in [(&mut self.font, font), (&mut self.icons, icons)] {
                if !new.is_invalid() {
                    let old = std::mem::replace(current, new);
                    if !old.is_invalid() {
                        let _ = DeleteObject(old.into());
                    }
                }
            }
        }
    }

    // The desktop's last pixel is a valid sample, but no pointer event can reach
    // the exclusive bound just beyond it. Keep all interior and seam coordinates intact.
    pub(super) fn drag_rect(&self, a: POINT, b: POINT) -> RECT {
        let mut r = rect(a, b);
        if r.right == self.w - 1 && r.left < r.right {
            r.right = self.w;
        }
        if r.bottom == self.h - 1 && r.top < r.bottom {
            r.bottom = self.h;
        }
        r
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe {
            for font in [self.font, self.icons] {
                if !font.is_invalid() {
                    let _ = DeleteObject(font.into());
                }
            }
        }
    }
}

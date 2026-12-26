use super::*;
use crate::palette::Swatch;

#[derive(Default)]
pub(super) struct Picker {
    pub rows: Vec<Swatch>,
    format: usize,
    pub current: usize,
    failed: bool,
}

fn value([r, g, b]: [u8; 3], format: usize) -> String {
    match format {
        1 => format!("rgb({r}, {g}, {b})"),
        2 => {
            let [r, g, b] = [r, g, b].map(|c| c as f32 / 255.);
            let hi = r.max(g).max(b);
            let lo = r.min(g).min(b);
            let delta = hi - lo;
            let light = (hi + lo) / 2.;
            let (h, s) = if delta == 0. {
                (0., 0.)
            } else {
                let hue = if r == hi {
                    (g - b) / delta
                } else if g == hi {
                    2. + (b - r) / delta
                } else {
                    4. + (r - g) / delta
                };
                (
                    (hue * 60.).rem_euclid(360.),
                    delta / (1. - (2. * light - 1.).abs()),
                )
            };
            format!(
                "hsl({}, {:.1}%, {:.1}%)",
                h.round() as i32 % 360,
                s * 100.,
                light * 100.
            )
        }
        _ => format!("#{r:02X}{g:02X}{b:02X}"),
    }
}

fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

unsafe fn label(dc: HDC, mut r: RECT, text: &str, color: COLORREF, align: DRAW_TEXT_FORMAT) {
    SetTextColor(dc, color);
    DrawTextW(
        dc,
        &mut wide(text),
        &mut r,
        align | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
}

impl Overlay {
    fn pixel(&self, x: i32, y: i32) -> [u8; 3] {
        let p = clamp_point(POINT { x, y }, &self.bounds());
        let i = ((p.y * self.w + p.x) * 4) as usize;
        let src = unsafe { self.src.pixels() };
        [src[i + 2], src[i + 1], src[i]]
    }

    fn copy_color(&mut self, text: String) {
        let bytes: Vec<u8> = text
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        self.picker.failed = crate::set_clipboard(&[crate::Clip::Id(13, &bytes)]).is_err();
        if !self.picker.failed {
            self.finish(None);
        }
    }

    fn shortcut_pixel(&self, screen: POINT) -> [u8; 3] {
        let p = POINT {
            x: screen.x - self.origin.x,
            y: screen.y - self.origin.y,
        };
        let p = if self.monitors.iter().any(|m| contains(&m.rect, p)) {
            p
        } else {
            self.mouse
        };
        self.pixel(p.x, p.y)
    }

    pub(super) fn pick_color(&mut self) {
        if !matches!(self.drag, Drag::None)
            || self.pressed.is_some()
            || self.seg_drag
            || self.privacy.active()
        {
            return;
        }
        let Some(r) = self.sel else {
            // A key can arrive before the final WM_MOUSEMOVE. Use the position at
            // key-down, not the previous move or a later live cursor position.
            let screen = point(LPARAM(unsafe { GetMessagePos() } as isize));
            self.copy_color(value(self.shortcut_pixel(screen), 0));
            return;
        };
        self.tip = None;
        self.set_tool(None);
        let rows = crate::palette::region(
            (r.right - r.left) as usize,
            (r.bottom - r.top) as usize,
            |x, y| self.pixel(r.left + x as i32, r.top + y as i32),
        );
        self.picker = Picker {
            rows,
            ..Default::default()
        };
    }

    fn panel(&self) -> RECT {
        let r = self.sel.unwrap();
        let monitor = self.ui_screen();
        let (w, h, gap) = (
            self.px(282.),
            self.px(56.) + self.px(34.) * self.picker.rows.len() as i32,
            self.px(10.),
        );
        let x = if r.right + gap + w <= monitor.right {
            r.right + gap
        } else if r.left - gap - w >= monitor.left {
            r.left - gap - w
        } else {
            r.right - w
        };
        let y = if r.bottom + gap + h <= monitor.bottom && x < r.right {
            r.bottom + gap
        } else {
            r.top
        };
        rect(
            fit_axis(x, monitor.left, monitor.right, w, gap),
            fit_axis(y, monitor.top, monitor.bottom, h, gap),
            w,
            h,
        )
    }

    fn color_slot(&self, index: usize) -> RECT {
        let r = self.panel();
        let slot = self.px(54.);
        if index < 3 {
            rect(
                r.right - self.px(10.) - (3 - index as i32) * slot,
                r.top + self.px(9.),
                slot,
                self.px(27.),
            )
        } else {
            let line = self.px(34.);
            rect(
                r.left + self.px(8.),
                r.top + self.px(44.) + (index - 3) as i32 * line,
                self.px(266.),
                line,
            )
        }
    }

    pub(super) fn color_hit(&self, p: POINT) -> Option<usize> {
        (0..3 + self.picker.rows.len()).find(|&i| contains(&self.color_slot(i), p))
    }

    fn copy_row(&mut self, i: usize) {
        self.copy_color(value(self.picker.rows[i].rgb, self.picker.format));
    }

    pub(super) fn color_click(&mut self, p: POINT) {
        match self.color_hit(p) {
            Some(i) if i < 3 => self.picker.format = i,
            Some(i) => self.copy_row(i - 3),
            None if !contains(&self.panel(), p) => self.picker = Picker::default(),
            _ => {}
        }
    }

    pub(super) fn color_key(&mut self, key: VIRTUAL_KEY) {
        let n = self.picker.rows.len();
        let i = self.picker.current;
        match key {
            VK_ESCAPE => self.picker = Picker::default(),
            VK_RETURN => self.copy_row(i),
            VK_UP => self.picker.current = (i + n - 1) % n,
            VK_DOWN => self.picker.current = (i + 1) % n,
            VK_LEFT => self.picker.format = (self.picker.format + 2) % 3,
            VK_RIGHT | VK_TAB => self.picker.format = (self.picker.format + 1) % 3,
            _ if key.0 == keys()[K_COLOR] => self.picker = Picker::default(),
            _ => {}
        }
    }

    pub(super) unsafe fn draw_colors(&mut self, dc: HDC) {
        let panel = self.panel();
        let rad = self.px(16.) as f32;
        Gfx::new(dc).glass_shadow(panel, rad, self.scale);
        self.acrylic(panel, rad);
        let fg = if self.dark {
            rgb(248, 248, 250)
        } else {
            rgb(24, 24, 27)
        };
        let soft = if self.dark { 0x21FFFFFF } else { 0x14000000 };
        let old = SelectObject(dc, self.font.into());
        let start = self.color_slot(0);
        label(
            dc,
            rect(
                panel.left + self.px(16.),
                start.top,
                self.px(92.),
                start.bottom - start.top,
            ),
            if self.picker.failed {
                "复制失败"
            } else {
                "选区主色"
            },
            fg,
            DT_LEFT,
        );
        for (i, name) in ["HEX", "RGB", "HSL"].iter().enumerate() {
            let r = self.color_slot(i);
            let active = i == self.picker.format;
            if active {
                Gfx::new(dc).round_rect(r, self.px(8.) as f32, ACCENT, None);
            }
            label(
                dc,
                r,
                name,
                if active { rgb(255, 255, 255) } else { fg },
                DT_CENTER,
            );
        }
        for (i, c) in self.picker.rows.iter().enumerate() {
            let r = self.color_slot(i + 3);
            let [red, green, blue] = c.rgb;
            {
                let g = Gfx::new(dc);
                if i == self.picker.current {
                    g.round_rect(r, self.px(8.) as f32, soft, None);
                }
                let tile = rect(
                    r.left + self.px(8.),
                    r.top + self.px(6.),
                    self.px(22.),
                    self.px(22.),
                );
                g.round_rect(
                    tile,
                    self.px(5.) as f32,
                    u32::from_be_bytes([255, red, green, blue]),
                    Some((0x42808080, 1.)),
                );
            }
            let mut text = r;
            text.left += self.px(40.);
            text.right -= self.px(8.);
            label(dc, text, &value(c.rgb, self.picker.format), fg, DT_LEFT);
            let share = if c.percent < 0.1 {
                "<0.1%".into()
            } else {
                format!("{:.1}%", c.percent)
            };
            label(dc, text, &share, fg, DT_RIGHT);
        }
        SelectObject(dc, old);
    }

    pub(super) fn color_lens(&self) -> Option<RECT> {
        if self.sel.is_some() || !matches!(self.drag, Drag::None) {
            return None;
        }
        let p = self.mouse;
        let screen = self.monitor_of(p);
        let gap = self.px(18.);
        let w = self.px(124.);
        let h = self.px(106.);
        let x = if p.x + gap + w > screen.right {
            p.x - gap - w
        } else {
            p.x + gap
        };
        let y = if p.y + gap + h > screen.bottom {
            p.y - gap - h
        } else {
            p.y + gap
        };
        Some(rect(
            fit_axis(x, screen.left, screen.right, w, 2),
            fit_axis(y, screen.top, screen.bottom, h, 2),
            w,
            h,
        ))
    }

    // Draw only into the paint DC. The back buffer stays clean for fast restoration on mouse move.
    pub(super) unsafe fn draw_lens(&self, dc: HDC, r: RECT) {
        let p = self.mouse;
        let step = self.px(8.);
        let x = (r.left + r.right - 13 * step) / 2;
        let y = r.top + self.px(6.);
        let tile = rect(x + 6 * step, y + 4 * step, step, step);
        Gfx::new(dc).round_rect(r, self.px(10.) as f32, 0xF51C1C1E, None);
        let _ = SetStretchBltMode(dc, COLORONCOLOR);
        let _ = StretchBlt(
            dc,
            x,
            y,
            13 * step,
            9 * step,
            Some(self.src.dc),
            p.x - 6,
            p.y - 4,
            13,
            9,
            SRCCOPY,
        );
        FrameRect(dc, &tile, HBRUSH(GetStockObject(WHITE_BRUSH).0));
        FrameRect(
            dc,
            &rect(tile.left - 1, tile.top - 1, step + 2, step + 2),
            HBRUSH(GetStockObject(BLACK_BRUSH).0),
        );
        let old = SelectObject(dc, self.font.into());
        SetBkMode(dc, TRANSPARENT);
        let key = keys()[K_COLOR];
        let text = if self.picker.failed {
            "复制失败".into()
        } else {
            let color = value(self.pixel(p.x, p.y), 0);
            if key == 0 { color } else { format!("{color}  ·  {}", key as u8 as char) }
        };
        label(
            dc,
            RECT {
                top: y + 9 * step,
                ..r
            },
            &text,
            rgb(255, 255, 255),
            DT_CENTER,
        );
        SelectObject(dc, old);
    }
}

#[cfg(test)]
mod tests {
    use super::value;
    #[test]
    fn color_formats() {
        assert_eq!(value([92, 120, 178], 0), "#5C78B2");
        assert_eq!(value([92, 120, 178], 1), "rgb(92, 120, 178)");
        assert_eq!(value([0, 255, 0], 2), "hsl(120, 100.0%, 50.0%)");
        assert_eq!(value([255; 3], 2), "hsl(0, 0.0%, 100.0%)");
    }
}

#[cfg(test)]
mod display_tests;

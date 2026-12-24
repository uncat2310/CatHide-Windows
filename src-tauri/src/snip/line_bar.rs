//! Contextual controls. The original toolbar never moves under the pointer.
use super::*;
use crate::ink::Settings;

impl Tool {
    fn presets(self) -> [u8; 5] {
        match self {
            Self::Mask => [8, 16, 32, 64, 96],
            Self::Eraser => [4, 8, 16, 32, 64],
            Self::Pen | Self::Arrow => [1, 2, 3, 5, 8],
        }
    }

    pub(super) fn width(self, style: Settings) -> u8 {
        match self {
            Self::Mask => style.mask.unwrap_or(32),
            Self::Eraser => style.eraser.unwrap_or(16),
            Self::Pen => style.pen.unwrap_or(3),
            Self::Arrow => style.arrow.unwrap_or(2),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Control {
    Curve(bool),
    Effect(MaskEffect),
    Width(u8),
    Value,
}

#[derive(Default)]
pub(super) struct LineBar {
    initial: Settings,
    pub style: Settings,
    pub rect: Option<RECT>,
    pub tool: Tool,
    slots: Vec<(RECT, Control)>,
    pub hover: Option<Control>,
    show_tip: bool,
    pub(super) pressed: Option<Control>,
    scrub: Option<(i32, u8)>,
    wheel: i32,
}

impl LineBar {
    pub fn new() -> Self {
        let initial = crate::ink::get_ink();
        Self {
            initial,
            style: initial,
            ..Self::default()
        }
    }
    pub fn save(&self) {
        crate::ink::finish_capture(self.initial, self.style);
    }

    pub fn hide(&mut self) {
        self.rect = None;
        self.hover = None;
        self.show_tip = false;
        self.pressed = None;
        self.scrub = None;
        self.wheel = 0;
    }

    pub fn layout(&mut self, tool: Tool, bar: RECT, sel: RECT, screen: RECT, scale: f32) {
        if tool != self.tool {
            self.hide();
        }
        self.tool = tool;
        let px = |x: f32| (x * scale).round() as i32;
        let (pad, gap, value) = (px(5.), px(6.), px(48.));
        let extra = match tool {
            Tool::Arrow => 2,
            Tool::Mask => 3,
            _ => 0,
        };
        let sep = if extra > 0 { px(12.) } else { 0 };
        let count = 5 + extra;
        let fixed = 2 * (pad + 2) + sep + value;
        let side = px(28.).min(((screen.right - screen.left - fixed - 8) / count).max(1));
        let width = side * count + fixed;
        let height = side + 2 * pad;
        let anchor = fit_axis(bar.left, screen.left, screen.right, width, 4);
        let above = (anchor, bar.top - gap - height);
        let below = (anchor, bar.bottom + gap);
        let mid_y = (bar.top + bar.bottom - height) / 2;
        let away = if bar.top + bar.bottom > sel.top + sel.bottom {
            below
        } else {
            above
        };
        let choices = [
            away,
            (bar.left - width - gap, mid_y),
            (bar.right + gap, mid_y),
            above,
            below,
            (anchor, sel.bottom + gap),
            (anchor, sel.top - height - gap),
        ]
        .map(|(x, y)| RECT {
            left: x,
            top: y,
            right: x + width,
            bottom: y + height,
        });
        let mut visible = choices.into_iter().filter(|r| {
            r.left >= screen.left
                && r.right <= screen.right
                && r.top >= screen.top
                && r.bottom <= screen.bottom
                && !intersects(&bar, r)
        });
        let Some(r) = visible
            .clone()
            .find(|r| !intersects(r, &sel))
            .or_else(|| visible.next())
        else {
            self.hide();
            return;
        };
        self.rect = Some(r);
        self.slots.clear();
        let mut x = r.left + pad + 2;
        let slot = |x: i32, w: i32| RECT {
            left: x,
            top: r.top + pad,
            right: x + w,
            bottom: r.bottom - pad,
        };
        if tool == Tool::Arrow {
            for curved in [false, true] {
                self.slots.push((slot(x, side), Control::Curve(curved)));
                x += side;
            }
        } else if tool == Tool::Mask {
            for style in [MaskEffect::Mosaic, MaskEffect::Blur, MaskEffect::Solid] {
                self.slots.push((slot(x, side), Control::Effect(style)));
                x += side;
            }
        }
        x += sep;
        for width in tool.presets() {
            self.slots.push((slot(x, side), Control::Width(width)));
            x += side;
        }
        self.slots.push((slot(x, value), Control::Value));
    }

    fn at(&self, p: POINT) -> Option<Control> {
        self.rect?;
        self.slots
            .iter()
            .find(|(r, _)| contains(r, p))
            .map(|(_, c)| *c)
    }
    pub fn width(&self) -> u8 {
        self.tool.width(self.style)
    }
    pub fn set(&mut self, px: i32) {
        let (slot, max) = match self.tool {
            Tool::Mask => (&mut self.style.mask, 120),
            Tool::Eraser => (&mut self.style.eraser, 120),
            Tool::Pen => (&mut self.style.pen, 32),
            Tool::Arrow => (&mut self.style.arrow, 32),
        };
        *slot = Some(px.clamp(1, max) as u8);
    }
    pub fn step(&mut self, steps: i32) {
        self.set(i32::from(self.width()) + steps);
    }
    pub fn scroll(&mut self, delta: i32) -> bool {
        // Precision touchpads can send fractions of a wheel detent.
        if self.wheel.signum() != delta.signum() {
            self.wheel = 0;
        }
        self.wheel += delta;
        let step = self.wheel / 120;
        self.wheel %= 120;
        if step == 0 {
            return false;
        }
        self.step(step);
        true
    }

    pub fn down(&mut self, p: POINT) -> bool {
        if !self.rect.is_some_and(|r| contains(&r, p)) {
            return false;
        }
        self.show_tip = false;
        self.pressed = self.at(p);
        if self.pressed == Some(Control::Value) {
            self.scrub = Some((p.x, self.width()));
        }
        true
    }

    pub fn moved(&mut self, p: POINT, scale: f32) {
        let hover = self.at(p);
        if self.hover != hover {
            self.show_tip = false;
        }
        self.hover = hover;
        if let Some((x, value)) = self.scrub {
            self.set(i32::from(value) + ((p.x - x) as f32 / (6.0 * scale)).round() as i32);
        }
    }

    pub fn up(&mut self, p: POINT, scale: f32) -> bool {
        let Some(pressed) = self.pressed.take() else {
            return false;
        };
        self.moved(p, scale);
        self.scrub = None;
        if self.hover == Some(pressed) {
            match pressed {
                Control::Curve(curved) => self.style.curved = curved,
                Control::Effect(style) => self.style.effect = style,
                Control::Width(px) => self.set(px.into()),
                Control::Value => {}
            }
        }
        true
    }

    pub fn clicked_curve(&self, p: POINT) -> Option<bool> {
        match self.pressed {
            Some(Control::Curve(bend)) if self.at(p) == self.pressed => Some(bend),
            _ => None,
        }
    }

    pub fn has_tip(&self) -> bool {
        self.rect.is_some() && self.show_tip
    }

    pub fn show_tip(&mut self) {
        self.show_tip = self.hover.is_some() && self.pressed.is_none();
    }

    pub fn tooltip(&self) -> Option<(RECT, String)> {
        if self.rect.is_none() || !self.show_tip {
            return None;
        }
        let hover = self.hover?;
        let rect = self.slots.iter().find(|(_, c)| *c == hover)?.0;
        let text = match hover {
            Control::Effect(MaskEffect::Mosaic) => "马赛克".into(),
            Control::Effect(MaskEffect::Blur) => "模糊".into(),
            Control::Effect(MaskEffect::Solid) => "纯色遮挡 · 黑".into(),
            Control::Curve(false) => "直箭头 · Shift 临时切换".into(),
            Control::Curve(true) => "弧形箭头 · Shift 临时切换".into(),
            Control::Width(px) => format!("{px} px"),
            Control::Value => "左右拖动或滚轮微调".into(),
        };
        Some((rect, text))
    }

    pub fn cursor(&self, p: POINT) -> Option<PCWSTR> {
        if self.scrub.is_some() || self.at(p) == Some(Control::Value) {
            return Some(IDC_SIZEWE);
        }
        self.rect.filter(|r| contains(r, p)).map(|_| IDC_ARROW)
    }

    fn active(&self, control: Control) -> bool {
        control == Control::Curve(self.style.curved)
            || control == Control::Effect(self.style.effect)
            || control == Control::Width(self.width())
    }

    pub fn highlight(&self) -> Option<RECT> {
        self.rect?;
        let hover = self.hover?;
        if self.active(hover) || self.pressed == Some(hover) {
            return None;
        }
        self.slots.iter().find(|(_, c)| *c == hover).map(|(r, _)| inset_button(*r))
    }

    pub fn value_rect(&self) -> Option<RECT> {
        self.rect?;
        self.slots.last().filter(|(_, c)| *c == Control::Value).map(|(r, _)| *r)
    }

    pub unsafe fn paint<G: ToolShapes>(&self, g: &G, dark: bool, scale: f32) {
        if self.rect.is_none() {
            return;
        }
        let normal = if dark { 0xFFE8E8E8 } else { 0xFF242428 };
        let hover = if dark { 0x21FFFFFF } else { 0x14000000 };
        let press = if dark { 0x3DFFFFFF } else { 0x26000000 };
        for &(rect, control) in &self.slots {
            let active = self.active(control);
            let fg = if active { 0xFFFFFFFF } else { normal };
            if active || (!G::LAYERED_HOVER && self.hover == Some(control)) || self.pressed == Some(control) {
                let bg = if active {
                    ACCENT
                } else if self.pressed == Some(control) {
                    press
                } else {
                    hover
                };
                g.round_rect(inset_button(rect), 7.0 * scale, bg, None);
            }
            let cx = (rect.left + rect.right) as f32 * 0.5;
            let cy = (rect.top + rect.bottom) as f32 * 0.5;
            let p = |x: f32, y: f32| P {
                x: cx + x * scale,
                y: cy + y * scale,
            };
            match control {
                Control::Effect(style) => match style {
                    MaskEffect::Mosaic => {
                        for y in [-5., 0., 5.] {
                            for x in [-5., 0., 5.] {
                                g.lines(&[p(x - 0.35, y), p(x + 0.35, y)], fg, 3.6 * scale);
                            }
                        }
                    }
                    MaskEffect::Blur => {
                        g.polygon(
                            &[
                                p(0., -8.),
                                p(4.2, -1.9),
                                p(5.2, 1.2),
                                p(-5.2, 1.2),
                                p(-4.2, -1.9),
                            ],
                            fg,
                        );
                        g.ellipse(p(0., 1.5), 5.2 * scale, fg, None);
                    }
                    MaskEffect::Solid => {
                        let a = p(-6.5, -6.5);
                        let b = p(6.5, 6.5);
                        g.round_rect(
                            RECT {
                                left: a.x.round() as i32,
                                top: a.y.round() as i32,
                                right: b.x.round() as i32,
                                bottom: b.y.round() as i32,
                            },
                            2.4 * scale,
                            fg,
                            None,
                        );
                        g.lines(&[p(20., -8.), p(20., 8.)], press, scale);
                    }
                },
                Control::Width(px) if matches!(self.tool, Tool::Mask | Tool::Eraser) => {
                    let i = self
                        .tool
                        .presets()
                        .iter()
                        .position(|&value| value == px)
                        .unwrap_or(0);
                    let radius = (2.5 + 1.5 * i as f32) * scale;
                    if self.tool == Tool::Eraser {
                        g.ellipse(p(0., 0.), radius, 0, Some((fg, 1.5 * scale)));
                    } else {
                        g.ellipse(p(0., 0.), radius, fg, None);
                    }
                }
                Control::Width(px) => {
                    let half = 8.0 - px as f32 / 2.0;
                    g.lines(&[p(-half, 0.), p(half, 0.)], fg, px as f32 * scale);
                }
                Control::Curve(bend) => {
                    Arrow {
                        start: p(-6., 6.),
                        tip: p(6., -6.),
                        width: 1.6 * scale,
                        control: bend.then(|| p(-7., -6.)),
                    }
                    .draw(g, fg);
                    if bend {
                        g.lines(&[p(20., -8.), p(20., 8.)], press, scale);
                    }
                }
                Control::Value => {}
            }
        }
    }

    pub unsafe fn value_label(&self, dc: HDC, font: HFONT, dark: bool) {
        if let Some(mut rc) = self.value_rect() {
            let old = SelectObject(dc, font.into());
            SetTextColor(
                dc,
                if dark {
                    rgb(232, 232, 232)
                } else {
                    rgb(36, 36, 40)
                },
            );
            DrawTextW(
                dc,
                &mut wide(&format!("{} px", self.width())),
                &mut rc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            SelectObject(dc, old);
        }
    }
}

impl Overlay {
    // The outline is a transient cursor, never part of the captured bitmap.
    pub(super) fn brush_cursor(&self) -> Option<RECT> {
        if !matches!(self.tool, Some(Tool::Mask | Tool::Eraser))
            || self.privacy.locked()
            || !self.picker.rows.is_empty()
            || !contains(&self.sel?, self.mouse)
            || self.line_bar.scrub.is_some()
            || self.line_bar.rect.is_some_and(|r| contains(&r, self.mouse))
            || self.toolbar_rect.is_some_and(|r| contains(&r, self.mouse))
            || self.inplace_track.is_some_and(|r| contains(&r, self.mouse))
            || (!self.marking()
                && (self.dragging_anything() || self.edges(&self.sel?, self.mouse) != 0))
        {
            return None;
        }
        let d = i32::from(self.line_bar.width()) / 2 + 5;
        let POINT { x, y } = self.mouse;
        Some(RECT {
            left: x - d,
            top: y - d,
            right: x + d + 1,
            bottom: y + d + 1,
        })
    }
    pub(super) unsafe fn draw_brush_cursor(&self, dc: HDC) {
        let p = P::of(self.mouse);
        let radius = (f32::from(self.line_bar.width()) / 2.).max(1.);
        let g = Gfx::new(dc);
        g.ellipse(p, radius, 0, Some((0xEDFFFFFF, 2.5)));
        g.ellipse(p, radius, 0, Some((0xE0000000, 1.)));
    }
}

#[cfg(test)]
mod tests;

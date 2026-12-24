//! Geometry is in output pixels. The editor receives [tail, tip] or
//! [tail, quadratic control, tip], never a flattened preview.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Gesture {
    pub start: P,
    pub width: f32,
    pub curved: bool,
    last: P,
    center: P,
    distance: f32,
}

impl Gesture {
    pub fn new(start: P, width: f32, curved: bool) -> Self {
        Self {
            start,
            width,
            curved,
            last: start,
            center: start,
            distance: 0.0,
        }
    }

    pub fn mark(&mut self, tip: P, bounds: RECT) -> Option<Arrow> {
        let length = self.start.dist(tip);
        if length <= 4.0 {
            return None;
        }
        let control = self.curved.then(|| {
            // Average over distance to ignore input polling rate and pauses.
            let step = self.last.dist(tip);
            if step > 0.0 {
                self.distance += step;
                let t = step / self.distance;
                self.center.x += ((self.last.x + tip.x) * 0.5 - self.center.x) * t;
                self.center.y += ((self.last.y + tip.y) * 0.5 - self.center.y) * t;
                self.last = tip;
            }
            let (dx, dy) = (tip.x - self.start.x, tip.y - self.start.y);
            // Screen coordinates have their origin at the top left.
            let (nx, ny) = (dy / length, -dx / length);
            let offset = |p: P| nx * (p.x - self.start.x) + ny * (p.y - self.start.y);
            let deviation = offset(self.center);
            let t = ((deviation.abs() / length - 0.015) / 0.055).clamp(0., 1.);
            let automatic = 0.26 * length;
            let manual = (3. * deviation).clamp(-0.75 * length, 0.75 * length);
            let bend = automatic + (manual - automatic) * t * t * (3. - 2. * t);
            let control = |d: f32| P {
                x: (self.start.x + 0.35 * dx + nx * d)
                    .clamp(bounds.left as f32, bounds.right as f32),
                y: (self.start.y + 0.35 * dy + ny * d)
                    .clamp(bounds.top as f32, bounds.bottom as f32),
            };
            let c = control(bend);
            if offset(c).abs() < bend.abs() * 0.25 {
                control(-bend)
            } else {
                c
            }
        });
        Some(Arrow {
            start: self.start,
            tip,
            control,
            width: self.width,
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Arrow {
    pub start: P,
    pub tip: P,
    pub control: Option<P>,
    pub width: f32,
}

impl Arrow {
    pub fn points(&self) -> impl Iterator<Item = &P> {
        std::iter::once(&self.start)
            .chain(self.control.iter())
            .chain(std::iter::once(&self.tip))
    }

    /// The notch and tip lie on the final tangent. Keep a visible shaft on short arrows.
    pub fn parts(&self) -> (Vec<P>, [P; 4], f32) {
        let (a, b) = (self.start, self.tip);
        let c = self.control.unwrap_or(a);
        let tangent = b.dist(c).max(0.0001);
        let (ux, uy) = ((b.x - c.x) / tangent, (b.y - c.y) / tangent);
        let head = (a.dist(b) * 0.68).min(tangent).min(self.width * 5.0);
        let half = head * 0.5;
        let base = P {
            x: b.x - ux * head * 0.85,
            y: b.y - uy * head * 0.85,
        };
        let back = P {
            x: b.x - ux * head,
            y: b.y - uy * head,
        };
        let shaft = if self.control.is_some() {
            let steps = (a.dist(b).sqrt() * 1.5).ceil().clamp(8.0, 96.0) as usize;
            (0..=steps)
                .map(|i| {
                    let t = i as f32 / steps as f32;
                    let u = 1.0 - t;
                    P {
                        x: u * u * a.x + 2.0 * u * t * c.x + t * t * base.x,
                        y: u * u * a.y + 2.0 * u * t * c.y + t * t * base.y,
                    }
                })
                .collect()
        } else {
            vec![a, base]
        };
        (
            shaft,
            [
                b,
                P {
                    x: back.x - uy * half,
                    y: back.y + ux * half,
                },
                base,
                P {
                    x: back.x + uy * half,
                    y: back.y - ux * half,
                },
            ],
            self.width.min(head * 0.4),
        )
    }

    pub fn hit_head(p: P, [tip, l, base, r]: &[P; 4]) -> bool {
        let side = |a: &P, b: &P| (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
        side(tip, l) >= 0. && side(r, tip) >= 0. && (side(l, base) >= 0. || side(base, r) >= 0.)
    }

    pub unsafe fn draw(&self, g: &impl ToolShapes, argb: u32) {
        let (shaft, head, width) = self.parts();
        g.lines(&shaft, argb, width);
        g.polygon(&head, argb);
    }
}

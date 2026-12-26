//! Exercise production window geometry and pixel paths without changing the Windows desktop.
use super::*;

const DPI: [u32; 6] = [96, 120, 144, 168, 192, 240];

fn pt(x: i32, y: i32) -> POINT {
    POINT { x, y }
}
fn mock(screens: &[RECT]) -> Overlay {
    mock_with_windows(screens, Vec::new())
}
fn mock_with_windows(screens: &[RECT], windows: Vec<(RECT, isize)>) -> Overlay {
    let origin = pt(
        screens.iter().map(|s| s.left).min().unwrap(),
        screens.iter().map(|s| s.top).min().unwrap(),
    );
    let w = screens.iter().map(|s| s.right).max().unwrap() - origin.x;
    let h = screens.iter().map(|s| s.bottom).max().unwrap() - origin.y;
    // Only the source bitmap is read. No screen capture, painting or system clipboard.
    unsafe {
        Overlay::new(
            origin,
            pt(50, 50),
            Surface::new(w, h).unwrap(),
            Surface::new(1, 1).unwrap(),
            screens
                .iter()
                .map(|rect| Screen {
                    rect: *rect,
                    dpi: 96,
                })
                .collect(),
            windows,
        )
    }
}
fn local(o: &Overlay, x: i32, y: i32) -> POINT {
    let (x, y) = (x - o.origin.x, y - o.origin.y);
    point(LPARAM(
        ((y as u32 & 65535) << 16 | (x as u32 & 65535)) as isize,
    ))
}
fn color(x: i32, y: i32) -> [u8; 3] {
    [
        x as u8,
        y as u8,
        ((x >> 8) * 31 + (y >> 8) * 17 + x * 3 + y * 5) as u8,
    ]
}
fn fill(o: &mut Overlay, r: RECT, f: impl Fn(i32, i32) -> [u8; 3]) {
    let stride = o.w as usize;
    let src = unsafe { o.src.pixels_mut() };
    for y in r.top..r.bottom {
        for x in r.left..r.right {
            let [red, g, b] = f(x, y);
            let i = 4 * ((y - o.origin.y) as usize * stride + (x - o.origin.x) as usize);
            src[i..i + 4].copy_from_slice(&[b, g, red, 0]);
        }
    }
}
fn drag(o: &mut Overlay, a: POINT, b: POINT) {
    o.sel = None;
    o.picker = Picker::default();
    o.toolbar.clear();
    o.toolbar_rect = None;
    o.mouse_move(a);
    o.mouse_down(a, false);
    o.mouse_move(pt((a.x + b.x) / 2, (a.y + b.y) / 2));
    o.mouse_up(b); // intentionally omit the final move
}
fn check_pixels(o: &mut Overlay, expected: RECT) {
    let sel = o.sel.unwrap();
    let shot = unsafe { o.output(Action::Copy, sel).unwrap() };
    assert_eq!(shot.origin, (expected.left, expected.top));
    assert_eq!(shot.width as i32, expected.right - expected.left);
    assert_eq!(shot.height as i32, expected.bottom - expected.top);
    for (i, pixel) in shot.rgba.as_chunks::<4>().0.iter().enumerate() {
        let x = expected.left + i as i32 % shot.width as i32;
        let y = expected.top + i as i32 / shot.width as i32;
        assert_eq!(pixel[..3], color(x, y));
    }
    for action in [Action::Edit, Action::Long, Action::Record] {
        let output = unsafe { o.output(action, sel).unwrap() };
        assert_eq!(output.origin, shot.origin);
        assert_eq!((output.width, output.height), (shot.width, shot.height));
        if action == Action::Edit {
            assert_eq!(output.rgba, shot.rgba);
        }
    }
}
fn inside(s: RECT, r: RECT) -> bool {
    s.left <= r.left && s.top <= r.top && s.right >= r.right && s.bottom >= r.bottom
}
fn check_controls(o: &mut Overlay) {
    o.picker = Picker::default();
    o.layout_toolbar();
    let s = o.ui_screen();
    assert!(o.monitors.iter().any(|m| m.rect == s));
    assert!(inside(s, o.toolbar_rect.unwrap()));
    for (slot, item, index) in &o.toolbar {
        assert!(inside(s, *slot));
        if item.is_some() {
            let center = pt((slot.left + slot.right) / 2, (slot.top + slot.bottom) / 2);
            assert_eq!(o.slot_at(center), Some(*index));
        }
    }
    o.picker.rows = (0..6)
        .map(|_| Swatch {
            rgb: [20, 30, 40],
            percent: 16.67,
        })
        .collect();
    let panel = o.panel();
    assert!(inside(s, panel));
    for i in 0..9 {
        let r = o.color_slot(i);
        assert!(inside(panel, r));
        assert_eq!(
            o.color_hit(pt((r.left + r.right) / 2, (r.top + r.bottom) / 2)),
            Some(i)
        );
    }
    o.picker = Picker::default();
}
#[test]
fn mixed_dpi_pixels_and_controls() {
    let primary = rect(0, 0, 3072, 1920);
    let cases = [
        (rect(3072, 0, 1920, 1080), 3072, 522, false),
        (rect(-2560, 0, 2560, 1440), 0, 731, false),
        (rect(80, -1080, 1920, 1080), 1056, 0, true),
        (rect(0, 1920, 2560, 1440), 1472, 1920, true),
        (rect(3072, -400, 1080, 1920), 3072, 517, false),
        (rect(-1920, 840, 1920, 1080), 0, 1301, false),
        (rect(-620, -1440, 2560, 1440), 465, 0, true),
        (rect(1140, 1920, 3840, 2160), 2000, 1920, true),
    ];
    for (other, x, y, horizontal_seam) in cases {
        let mut o = mock(&[primary, other]);
        let area = rect(x - 44, y - 34, 88, 68);
        let a = local(&o, area.left, area.top);
        let b = local(&o, area.right, area.bottom);
        for start in DPI {
            for dest in DPI {
                if start == dest {
                    continue;
                }
                o.monitors[0].dpi = start;
                o.monitors[1].dpi = dest;
                fill(&mut o, area, color);
                for t in [-19, -3, -2, -1, 0, 1, 2, 3, 19] {
                    let (xx, yy) = if horizontal_seam {
                        (x, y + t)
                    } else {
                        (x + t, y)
                    };
                    let pos = local(&o, xx, yy);
                    o.sel = None;
                    o.mouse_move(pos);
                    assert_eq!(o.pixel(o.mouse.x, o.mouse.y), color(xx, yy));
                    let dpi = if contains(&primary, pt(xx, yy)) {
                        start
                    } else {
                        dest
                    };
                    assert_eq!(o.scale, dpi as f32 / 96.);
                    let lens = o.color_lens().unwrap();
                    assert_eq!(
                        lens.right - lens.left,
                        (124. * dpi as f32 / 96.).round() as i32
                    );
                    assert!(inside(o.monitor_of(pos), lens) && !contains(&lens, pos));
                }
                for (first, last) in [
                    (a, b),
                    (b, a),
                    (pt(a.x, b.y), pt(b.x, a.y)),
                    (pt(b.x, a.y), pt(a.x, b.y)),
                ] {
                    drag(&mut o, first, last);
                    check_pixels(&mut o, area);
                }
                fill(&mut o, area, |i, j| {
                    let first = if horizontal_seam { j < y } else { i < x };
                    if first {
                        [92, 120, 178]
                    } else {
                        [221, 88, 72]
                    }
                });
                o.pick_color();
                assert_eq!(o.picker.rows.len(), 2);
                for rgb in [[92, 120, 178], [221, 88, 72]] {
                    assert!(o
                        .picker
                        .rows
                        .iter()
                        .any(|v| v.rgb == rgb && v.percent == 50.));
                }
                check_controls(&mut o);
                let screen = o.monitors[1].rect;
                o.sel = Some(rect(screen.left + 60, screen.top + 80, 350, 210));
                check_controls(&mut o);
                assert_eq!(o.ui_screen(), screen);
                assert_eq!(o.scale, dest as f32 / 96.);
            }
        }
    }
}
#[test]
fn gap_and_portrait_controls_stay_on_one_monitor() {
    let mut o = mock(&[rect(0, 0, 3072, 1920), rect(3072, 0, 1920, 1080)]);
    for dpi in DPI {
        o.monitors[0].dpi = dpi;
        o.monitors[1].dpi = 96;
        drag(&mut o, pt(2850, 1700), pt(3760, 850));
        // Centre falls outside both screens; more pixels are on the primary.
        assert_eq!(o.ui_screen(), o.monitors[0].rect);
        check_controls(&mut o);
        o.mouse_move(pt(3300, 600));
        assert_eq!(o.ui_screen(), o.monitors[0].rect);
    }
    for w in [640, 720, 768, 900, 1080] {
        o.monitors[1].rect = rect(3072, 0, w, 1080);
        o.monitors[1].dpi = 240;
        o.sel = Some(rect(3072, 0, w, 1080));
        check_controls(&mut o);
    }
}
#[test]
fn release_move_resize_and_desktop_edges() {
    let mut o = mock(&[rect(0, 0, 800, 600)]);
    o.mouse_down(pt(10, 10), false);
    o.mouse_up(pt(188, 122));
    assert_eq!(o.sel, Some(rect(10, 10, 178, 112)));
    o.mouse_down(pt(100, 60), false);
    o.mouse_move(pt(102, 61));
    o.mouse_up(pt(110, 70));
    assert_eq!(o.sel, Some(rect(20, 20, 178, 112)));
    o.mouse_down(pt(198, 132), false);
    o.mouse_move(pt(328, 220));
    o.mouse_up(pt(799, 599));
    assert_eq!(o.sel, Some(rect(20, 20, 780, 580)));
    let full = rect(0, 0, 800, 600);
    fill(&mut o, full, color);
    for (a, b) in [(pt(0, 0), pt(799, 599)), (pt(799, 599), pt(0, 0))] {
        drag(&mut o, a, b);
        check_pixels(&mut o, full);
        assert_eq!(o.pixel(799, 599), color(799, 599));
    }
    drag(&mut o, pt(20, 20), pt(198, 132));
    assert_eq!(o.sel, Some(rect(20, 20, 178, 112)));
}
#[test]
fn three_screens_and_negative_origins() {
    let mut o = mock(&[
        rect(0, 0, 3072, 1920),
        rect(-1920, 300, 1920, 1080),
        rect(3072, -420, 1080, 1920),
    ]);
    let area = rect(-433, 660, 4134, 40);
    fill(&mut o, area, color);
    let a = local(&o, area.left, area.top);
    let b = local(&o, area.right, area.bottom);
    for dpi in [96, 144, 192, 240] {
        o.monitors[0].dpi = dpi;
        o.monitors[1].dpi = 120;
        o.monitors[2].dpi = 168;
        for (start, end) in [(a, b), (b, a)] {
            drag(&mut o, start, end);
            check_pixels(&mut o, area);
            check_controls(&mut o);
        }
    }
}

#[test]
fn reflow_preserves_existing_ink_and_hit_testing() {
    let mut o = mock(&[rect(0, 0, 1200, 840), rect(1200, 0, 1080, 1440)]);
    o.monitors[0].dpi = 192;
    let selection = rect(1040, 140, 280, 180);
    o.sel = Some(selection);
    o.layout_toolbar();
    let ink = P::of(pt(1250, 220));
    o.set_tool(Some(Tool::Pen));
    o.line_bar.style.pen = Some(6);
    o.mouse_down(pt(1250, 220), false);
    o.mouse_up(pt(1250, 220));
    let before = unsafe { o.output(Action::Edit, selection).unwrap() };
    assert_eq!(before.marks[0].width, 6.0);
    // Resizing crosses the seam without changing the mark's physical position.
    o.mouse_down(pt(1040, 230), false);
    o.mouse_up(pt(1170, 230));
    o.layout_toolbar();
    assert_eq!(o.scale, 1.);
    let after = unsafe { o.output(Action::Edit, o.sel.unwrap()).unwrap() };
    assert_eq!(before.marks[0].width, after.marks[0].width);
    assert_eq!(after.marks[0].points[0], [80., 80.]);
    assert!(o.wipes_anything(&[ink], 16.));
    o.reset_marks();
    o.sync_scale();
    assert_eq!(o.ink_scale, 1.);
    o.sel = None;
    for _ in 0..20 {
        for x in [1199, 1200] {
            o.mouse_move(pt(x, 300));
            assert_eq!(o.scale, if x < 1200 { 2. } else { 1. });
            assert!(!o.font.is_invalid() && !o.icons.is_invalid());
        }
    }
}

#[test]
fn color_shortcut_uses_key_position_even_if_mouse_move_is_pending() {
    let left = rect(-960, -240, 960, 720);
    let right = rect(0, 0, 1280, 800);
    let mut o = mock(&[left, right]);
    o.monitors[1].dpi = 192;
    let previous = pt(1200, 760);
    fill(&mut o, rect(previous.x, previous.y, 1, 1), color);
    let last = local(&o, previous.x, previous.y);
    o.mouse_move(last);
    for r in [left, right] {
        for x in [r.left, r.left + 1, r.right - 2, r.right - 1] {
            for y in [r.top, r.top + 1, r.bottom - 2, r.bottom - 1] {
                fill(&mut o, rect(x, y, 1, 1), color);
                let packed = (y as u32 & 0xffff) << 16 | (x as u32 & 0xffff);
                assert_eq!(
                    o.shortcut_pixel(point(LPARAM(packed as isize))),
                    color(x, y)
                );
            }
        }
    }
    // Neither the gap above the primary screen nor an out-of-range point
    // should turn into a clamped edge pixel.
    for p in [pt(10, -20), pt(right.right, right.bottom)] {
        assert_eq!(o.shortcut_pixel(p), color(previous.x, previous.y));
    }
}

fn recording(o: &mut Overlay) -> Shot {
    o.key(keys()[K_RECORD]);
    assert!(o.done && o.result == Some(Action::Record));
    unsafe { o.output(Action::Record, o.sel.unwrap()).unwrap() }
}

#[test]
fn direct_recording_uses_the_monitor_even_when_a_window_fills_it() {
    let screen = rect(0, 0, 640, 480);
    let mut o = mock_with_windows(&[screen], vec![(screen, 101)]);
    let shot = recording(&mut o);
    assert_eq!(shot.window, None);
    assert_eq!((shot.origin, shot.width, shot.height), ((0, 0), 640, 480));

    // Only an explicit click selects the window, even with identical bounds.
    let mut o = mock_with_windows(&[screen], vec![(screen, 101), (screen, 102)]);
    let p = pt(130, 120);
    o.mouse_down(p, false);
    o.mouse_up(p);
    assert_eq!(recording(&mut o).window, Some(101));
}

#[test]
fn a_drag_matching_a_window_stays_an_area_recording() {
    let screen = rect(0, 0, 640, 480);
    let target = rect(40, 60, 400, 240);
    let mut o = mock_with_windows(&[screen], vec![(target, 102)]);
    drag(&mut o, pt(40, 60), pt(440, 300));
    assert_eq!(o.sel, Some(target));
    assert_eq!(recording(&mut o).window, None);
}

#[test]
fn moving_an_explicit_selection_cannot_switch_the_recorded_window() {
    let screen = rect(0, 0, 640, 480);
    let first = rect(20, 20, 260, 200);
    let second = rect(330, 20, 260, 200);
    let mut o = mock_with_windows(&[screen], vec![(first, 101), (second, 102)]);
    let p = pt(100, 100);
    o.mouse_down(p, false);
    o.mouse_up(p);
    assert_eq!(o.sel, Some(first));
    o.mouse_down(p, false);
    o.mouse_up(pt(410, 100));
    assert_eq!(o.sel, Some(second));
    assert_eq!(recording(&mut o).window, None);
}

#[test]
fn resizing_back_to_the_original_bounds_does_not_reselect_the_window() {
    let screen = rect(0, 0, 640, 480);
    let target = rect(30, 20, 280, 180);
    let mut o = mock_with_windows(&[screen], vec![(target, 102)]);
    let p = pt(110, 100);
    o.mouse_down(p, false);
    o.mouse_up(p);
    o.mouse_down(pt(310, 200), false);
    o.mouse_move(pt(428, 311));
    assert_ne!(o.sel, Some(target));
    o.mouse_up(pt(310, 200));
    assert_eq!(o.sel, Some(target));
    assert_eq!(recording(&mut o).window, None);
}

#[test]
fn recording_on_a_left_monitor_keeps_the_desktop_offset() {
    let screen = rect(-640, -20, 640, 480);
    let mut o = mock_with_windows(&[screen, rect(0, 0, 800, 600)], vec![(screen, 103)]);
    o.mouse_move(pt(300, 160));
    let shot = recording(&mut o);
    assert_eq!(shot.window, None);
    assert_eq!((shot.origin, shot.width, shot.height), ((-640, -20), 640, 480));
}

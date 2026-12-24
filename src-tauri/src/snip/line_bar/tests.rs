//! Run the real Win32 overlay on in-memory desktops. This exercises hit targets,
//! DPI reflow, GDI+ painting, editor hand-off and copy/save without reading the display.
use super::*;

fn pt(x: i32, y: i32) -> POINT {
    POINT { x, y }
}
fn center(r: RECT) -> POINT {
    pt((r.left + r.right) / 2, (r.top + r.bottom) / 2)
}
fn click(o: &mut Overlay, point: POINT) {
    o.mouse_move(point);
    o.mouse_down(point, false);
    o.mouse_up(point);
    o.layout_toolbar();
}
fn tool(o: &mut Overlay, t: Tool) {
    let r = o
        .toolbar
        .iter()
        .find(|(_, item, _)| *item == Some(Item::Tool(t)))
        .unwrap()
        .0;
    click(o, center(r));
    assert!(o.tool == Some(t));
}
fn button(o: &mut Overlay, c: Control) {
    let r = o
        .line_bar
        .slots
        .iter()
        .find(|(_, action)| *action == c)
        .unwrap()
        .0;
    click(o, center(r));
}
fn png(name: &str, w: u32, h: u32, bytes: &[u8]) {
    if let Some(path) = std::env::var_os("CATHIDE_INK_SAMPLES") {
        let file = std::path::Path::new(&path).join(format!("{name}.png"));
        std::fs::write(file, crate::encode_png(w, h, bytes).unwrap()).unwrap();
    }
}

#[test]
fn controls_reflow_at_edges_and_stay_out_of_the_selection() {
    let mut b = LineBar::default();
    for scale in [1., 1.25, 1.5, 1.75, 2., 2.5] {
        for t in [Tool::Pen, Tool::Arrow, Tool::Mask, Tool::Eraser] {
            for (left, top) in [(0, 0), (-1320, 255), (3840, -900)] {
                let screen = RECT {
                    left,
                    top,
                    right: left + 1400,
                    bottom: top + 920,
                };
                let sel = RECT {
                    left: left + 52,
                    top: top + 142,
                    right: left + 1100,
                    bottom: top + 620,
                };
                for y in [top + 18, top + 630, top + 805] {
                    let bar = RECT {
                        left: left + 10,
                        top: y,
                        right: left + 740,
                        bottom: y + 100,
                    };
                    b.layout(t, bar, sel, screen, scale);
                    let line = b.rect.unwrap();
                    assert!(!intersects(&line, &bar));
                    assert!(!intersects(&line, &sel));
                    assert!(
                        line.left >= left
                            && line.right <= screen.right
                            && line.top >= top
                            && line.bottom <= screen.bottom
                    );
                    assert_eq!(
                        b.slots.len(),
                        match t {
                            Tool::Arrow => 8,
                            Tool::Mask => 9,
                            _ => 6,
                        }
                    );
                    for &(r, c) in &b.slots {
                        assert_eq!(b.at(center(r)), Some(c));
                    }
                }
            }
        }
    }
}

#[test]
fn drag_controls_and_high_resolution_wheel() {
    let mut b = LineBar::default();
    let bar = RECT {
        left: 110,
        top: 620,
        right: 722,
        bottom: 662,
    };
    b.layout(
        Tool::Arrow,
        bar,
        RECT {
            left: 0,
            top: 0,
            right: 720,
            bottom: 600,
        },
        RECT {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 960,
        },
        1.,
    );
    assert_eq!(b.width(), 2);
    assert!(!b.scroll(50));
    assert!(b.scroll(70));
    assert_eq!(b.width(), 3);
    b.scroll(-1200);
    assert_eq!(b.width(), 1);
    let p = center(b.slots.last().unwrap().0);
    assert!(b.down(p));
    b.moved(pt(p.x + 60, p.y + 30), 1.);
    assert_eq!(b.width(), 11);
    assert!(b.up(pt(p.x + 200, p.y), 1.));
    assert_eq!(b.width(), 32);
    assert_eq!(Tool::Pen.width(b.style), 3);
}

#[test]
fn overlay_routes_mixed_ink_to_copy_save_and_editor() {
    unsafe {
        let mut token = 0;
        let input = gp::GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        assert_eq!(
            gp::GdiplusStartup(&mut token, &input, std::ptr::null_mut()),
            gp::Ok
        );
        for scale in [1, 2] {
            let (w, h) = (968 * scale, 566 * scale);
            let scr = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            let sel = RECT {
                left: 136 * scale,
                top: 66 * scale,
                right: 832 * scale,
                bottom: 390 * scale,
            };
            let mut o = Overlay::new(
                pt(0, 0),
                pt(450, 180),
                Surface::new(w, h).unwrap(),
                Surface::new(w, h).unwrap(),
                vec![Screen {
                    rect: scr,
                    dpi: (96 * scale) as u32,
                }],
                vec![],
            );
            o.src
                .pixels_mut()
                .as_chunks_mut::<4>()
                .0
                .fill([251, 248, 246, 0]);
            o.line_bar.style = Settings::default();
            let at = |x, y| pt(x * scale, y * scale);
            o.mouse_down(at(136, 66), false);
            o.mouse_move(at(832, 390));
            o.mouse_up(at(832, 390));
            o.layout_toolbar();
            assert_eq!(o.sel, Some(sel));
            let bar = o.toolbar_rect;
            assert!(o.line_bar.rect.is_none());
            tool(&mut o, Tool::Pen);
            assert_eq!(o.toolbar_rect, bar);
            for (i, px) in [1, 2, 3, 5, 8].into_iter().enumerate() {
                button(&mut o, Control::Width(px));
                let y = 106 + i as i32 * 56;
                o.mouse_down(at(190, y), false);
                if i != 0 {
                    o.mouse_move(at(324, y));
                }
                o.mouse_up(at(324, y));
            }
            tool(&mut o, Tool::Arrow);
            assert_eq!(o.line_bar.width(), 2);
            o.key(VK_OEM_4.0);
            assert_eq!(o.line_bar.width(), 1);
            o.key(VK_OEM_6.0);
            for (i, px) in [1, 2, 3, 5, 8].into_iter().enumerate() {
                let y = 106 + i as i32 * 56;
                button(&mut o, Control::Width(px));
                button(&mut o, Control::Curve(false));
                o.mouse_down(at(390, y), false);
                // Release without a final WM_MOUSEMOVE.
                o.mouse_up(at(540, y));
                button(&mut o, Control::Curve(true));
                o.mouse_down(at(605, y + 6), false);
                o.mouse_move(at(654, y - 9));
                o.mouse_up(at(760, y - 2));
            }
            button(&mut o, Control::Width(2));
            let target = Surface::new(w, h).unwrap();
            o.mouse_move(at(350, 170));
            verify_partial_redraw(&mut o, &target, sel, scale);
            for dark in [false, true] {
                o.dark = dark;
                o.glass_cache.clear();
                o.paint(target.dc);
                let _ = GdiFlush();
                png(
                    &format!("win-quick-{scale}-{dark}"),
                    w as u32,
                    h as u32,
                    &rgba_region(target.pixels(), w, scr),
                );
            }
            button(&mut o, Control::Curve(false));
            click(&mut o, at(420, 370));
            button(&mut o, Control::Width(5));
            button(&mut o, Control::Curve(true));
            click(&mut o, at(514, 364));
            let arrow = o.pending_arrow.expect("second click");
            assert!(arrow.control.is_some());
            assert_eq!(arrow.width, 5.);
            assert!(o.wheel_ink(-120));
            assert_eq!(o.pending_arrow.unwrap().width, 4.);
            button(&mut o, Control::Curve(false));
            assert!(o.pending_arrow.unwrap().control.is_none());
            button(&mut o, Control::Width(2));
            button(&mut o, Control::Curve(true));
            assert_eq!(o.pending_arrow.unwrap().width, 2.);
            assert!(o.pending_arrow.unwrap().control.is_some());
            o.right_click();
            assert_eq!(o.marks.len(), 16);
            o.key(b'B' as u16);
            assert!(o.tool == Some(Tool::Pen));
            o.key(b'V' as u16);
            assert!(o.tool == Some(Tool::Arrow));
            o.layout_toolbar();
            tool(&mut o, Tool::Eraser);
            assert!(o.line_bar.rect.is_some());
            assert_eq!(o.line_bar.width(), 16);
            click(&mut o, at(450, 106));
            assert_eq!(o.marks.len(), 17);
            o.undo();
            let before = o.output(Action::Copy, sel).unwrap();
            // A fast swipe without an intermediate move crosses just the thin
            // shaft. Both endpoints are outside the hit radius.
            o.mouse_down(at(450, 82), false);
            o.mouse_up(at(450, 132));
            assert!(matches!(o.marks.last(), Some(Mark::Erase(p,16.)) if p.len() == 2));
            let wiped = o.output(Action::Copy, sel).unwrap();
            let clean = o.output(Action::Edit, sel).unwrap();
            assert_eq!(clean.marks[16].kind, "eraser");
            let pixel =
                |x: usize| 4 * (40 * scale as usize * clean.width as usize + x * scale as usize);
            let i = pixel(450 - 136);
            let side = pixel(411 - 136);
            assert_eq!(&clean.rgba[i..i + 3], &wiped.rgba[i..i + 3]);
            assert_ne!(&before.rgba[i..i + 3], &wiped.rgba[i..i + 3]);
            assert_eq!(&before.rgba[side..side + 3], &wiped.rgba[side..side + 3]);
            png(
                &format!("win-erased-{scale}"),
                wiped.width,
                wiped.height,
                &wiped.rgba,
            );
            if let Ok(path) = std::env::var("CATHIDE_INK_SAMPLES") {
                let file = std::path::Path::new(&path).join(format!("win-erase-{scale}.bin"));
                let image = crate::encode_png(clean.width, clean.height, &clean.rgba).unwrap();
                std::fs::write(file, crate::capture_packet(image, &clean.marks, false).unwrap()).unwrap();
            }
            o.undo();
            assert!(before.rgba == o.output(Action::Copy, sel).unwrap().rgba);
            o.mouse_down(at(360, 82), false);
            o.mouse_up(at(360, 132));
            assert_eq!(o.marks.len(), 16);
            tool(&mut o, Tool::Arrow);
            assert_eq!(o.line_bar.width(), 2);
            assert!(o.line_bar.style.curved);
            // The drag only caches the selection, leaving the frozen screen intact.
            // Verify that committed ink survives, but no preview survives a
            // new selection, undo or mouse-up.
            let original_source = o.src.pixels().to_vec();
            let committed = o.output(Action::Copy, sel).unwrap().rgba;
            for t in [Tool::Pen, Tool::Arrow] {
                tool(&mut o, t);
                o.mouse_down(at(303, 202), false);
                o.mouse_move(at(455, 214));
                o.paint(target.dc);
                assert_eq!(o.drag_base.as_ref().map(|(r, _)| *r), Some(sel));
                let (_, base) = o.drag_base.as_ref().unwrap();
                assert_eq!((base.w, base.h), (sel.right - sel.left, sel.bottom - sel.top));
                o.mouse_move(at(576, 223));
                o.paint(target.dc);
                o.mouse_up(at(579, 223));
                assert!(o.drag_base.is_none());
                assert!(original_source == o.src.pixels());
                o.undo();
                o.paint(target.dc);
                assert!(committed == o.output(Action::Copy, sel).unwrap().rgba);
            }
            let edit = o.output(Action::Edit, sel).unwrap();
            let copy = o.output(Action::Copy, sel).unwrap();
            let save = o.output(Action::Save, sel).unwrap();
            png(
                &format!("win-clean-{scale}"),
                edit.width,
                edit.height,
                &edit.rgba,
            );
            if let Some(path) = std::env::var_os("CATHIDE_INK_SAMPLES") {
                let original = crate::encode_png(edit.width, edit.height, &edit.rgba).unwrap();
                let packet = crate::capture_packet(original, &edit.marks, false).unwrap();
                let file = std::path::Path::new(&path).join(format!("win-edit-{scale}.bin"));
                std::fs::write(file, packet).unwrap();
            }
            assert_eq!(copy.rgba, save.rgba);
            assert_ne!(copy.rgba, edit.rgba);
            png(
                &format!("win-mixed-{scale}"),
                copy.width,
                copy.height,
                &copy.rgba,
            );
            assert_eq!(edit.marks.len(), 16);
            for (i, px) in [1, 2, 3, 5, 8].into_iter().enumerate() {
                assert_eq!(edit.marks[i].width, px as f32);
                assert_eq!(edit.marks[5 + 2 * i].width, px as f32);
                assert_eq!(edit.marks[6 + 2 * i].width, px as f32);
                assert_eq!(edit.marks[5 + 2 * i].points.len(), 2);
                assert_eq!(edit.marks[6 + 2 * i].points.len(), 3);
                let y = (40 + i as i32 * 56) * scale;
                let coverage: f32 = (y - 14..=y + 14)
                    .map(|row| {
                        let index =
                            4 * (row as usize * copy.width as usize + (120 * scale) as usize);
                        f32::from(248u8.saturating_sub(copy.rgba[index + 1])) / 189.
                    })
                    .sum();
                assert!(
                    (coverage - px as f32).abs() < 0.65,
                    "{scale}x: {px} px => {coverage}"
                );
            }
            o.mouse_down(at(351, 209), false);
            o.mouse_move(at(531, 210));
            o.paint(target.dc);
            assert!(o.drag_base.is_some());
            o.reset_marks();
            assert!(o.drag_base.is_none());
            assert!(original_source == o.src.pixels());
            o.drag = Drag::None;
            check_mask_strokes(&mut o, &target, sel, scale);
        }
        gp::GdiplusShutdown(token);
    }
}

#[test]
fn arrowhead_follows_the_bend_and_hit_testing_ignores_empty_corners() {
    let rect = RECT {
        left: 0,
        top: 0,
        right: 460,
        bottom: 300,
    };
    let start = P { x: 50., y: 150. };
    let tip = P { x: 350., y: 150. };
    for dx in [-1., 1.] {
        let mut gesture = Gesture::new(start, 8., true);
        gesture.mark(
            P {
                x: 200.,
                y: 150. + 80. * dx,
            },
            rect,
        );
        let arrow = gesture.mark(tip, rect).unwrap();
        assert!((arrow.control.unwrap().y - start.y) * dx > 40.);
        let (shaft, head, width) = arrow.parts();
        assert_eq!(width, 8.);
        assert_eq!(*shaft.last().unwrap(), head[2]);
        let inside = P {
            x: (tip.x + head[2].x) * 0.5,
            y: (tip.y + head[2].y) * 0.5,
        };
        assert!(Arrow::hit_head(inside, &head));
        assert!(!Arrow::hit_head(
            P {
                x: tip.x + 12.,
                y: tip.y
            },
            &head
        ));
    }
    let mut short = Gesture::new(start, 32., false);
    let (_, _, width) = short.mark(P { x: 58., y: 150. }, rect).unwrap().parts();
    assert!(width < 3.);
}

/// A fresh render must match the retained one even when a previous label, tool
/// row or resize handle no longer falls within the selection.
unsafe fn verify_partial_redraw(o: &mut Overlay, target: &Surface, sel: RECT, scale: i32) {
    let mut check = |r| {
        o.sel = Some(r);
        o.paint(target.dc);
        assert!(GdiFlush().as_bool());
        let incremental = o.back.pixels().to_vec();
        o.dirty = o.bounds();
        o.paint(target.dc);
        assert!(GdiFlush().as_bool());
        assert!(incremental == o.back.pixels(), "stale pixels at {scale}x for {r:?}");
    };
    for (l, t, r, b) in [(0, 0, 968, 566), (720, 483, 943, 553), (12, 32, 83, 106), (630, 6, 920, 540)] {
        check(RECT { left: l * scale, top: t * scale, right: r * scale, bottom: b * scale });
    }
    check(sel);
}

/// A textured selection at a non-zero offset reveals sampling-origin and DPI errors.
unsafe fn check_mask_strokes(o: &mut Overlay, target: &Surface, sel: RECT, scale: i32) {
    let at = |x, y| pt((x + 136) * scale, (y + 66) * scale);
    let stride = o.w as usize;
    for (index, p) in o
        .src
        .pixels_mut()
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .enumerate()
    {
        let (x, y) = (index % stride, index / stride);
        *p = [
            (x % 240) as u8,
            (y % 240) as u8,
            if ((x / 3 + y / 4) & 1) == 0 { 220 } else { 10 },
            0,
        ];
    }
    o.dirty = o.bounds();
    o.layout_toolbar();
    let bar = o.toolbar_rect;
    o.key(b'M' as u16);
    o.layout_toolbar();
    assert_eq!(o.tool, Some(Tool::Mask));
    assert_eq!(o.line_bar.width(), 32);
    assert_eq!(o.line_bar.style.effect, MaskEffect::Blur);
    let mask_row = o.line_bar.rect.unwrap();
    o.mouse_move(center(o.line_bar.slots[0].0));
    assert!(o.line_bar.tooltip().is_none());
    o.line_bar.show_tip();
    assert_eq!(o.line_bar.tooltip().unwrap().1, "马赛克");
    o.mouse_move(center(o.line_bar.slots[2].0));
    assert!(o.line_bar.tooltip().is_none());
    for px in [8, 16, 32, 64, 96] {
        button(o, Control::Width(px));
        assert_eq!(o.line_bar.width(), px);
        assert_eq!(o.toolbar_rect, bar);
    }
    o.line_bar.step(500);
    assert_eq!(o.line_bar.width(), 120);
    for (i, style) in [MaskEffect::Mosaic, MaskEffect::Blur, MaskEffect::Solid]
        .into_iter()
        .enumerate()
    {
        let y = 56 + i as i32 * 100;
        button(o, Control::Effect(style));
        assert_eq!(o.line_bar.style.effect, style);
        button(o, Control::Width([64, 32, 96][i]));
        o.mouse_down(at(64, y), false);
        o.mouse_move(at(233, y));
        o.paint(target.dc);
        o.mouse_up(at(630, y));
        o.paint(target.dc);
        assert_eq!(o.line_bar.rect, Some(mask_row));
    }
    o.mouse_move(at(200, 190));
    assert!(o.brush_cursor().is_some());
    o.mouse_move(center(mask_row));
    assert!(o.brush_cursor().is_none());
    o.paint(target.dc);
    let preview = rgba_region(target.pixels(), o.w, sel);
    let all = rgba_region(target.pixels(), o.w, o.bounds());
    png(
        &format!("win-mask-quick-{scale}"),
        o.w as u32,
        o.h as u32,
        &all,
    );
    let before = o.output(Action::Copy, sel).unwrap();
    let edit = o.output(Action::Edit, sel).unwrap();
    let pixel =
        |x: i32, y: i32| ((y * scale) as usize * edit.width as usize + (x * scale) as usize) * 4;
    for y in [56, 156, 256] {
        let i = pixel(235, y);
        assert_eq!(
            &preview[i..i + 3],
            &before.rgba[i..i + 3],
            "preview alignment {y}"
        );
        assert_ne!(&before.rgba[i..i + 3], &edit.rgba[i..i + 3], "style {y}");
    }
    let i = pixel(235, 256);
    assert_eq!(&before.rgba[i..i + 3], &[20, 20, 20]);
    let i = pixel(235, 156);
    assert!(
        (90..138).contains(&before.rgba[i]),
        "blur sample {}",
        before.rgba[i]
    );
    let i = pixel(235, 56);
    let block = (edit.width as f32 / 65.).round() as i32;
    let channel =
        |x: i32, off: i32| ((((x * scale) / block) * block + block / 2 + off * scale) % 240) as u8;
    assert!(
        before.rgba[i + 2].abs_diff(channel(235, 136)) <= 1,
        "mosaic x sample {:?}",
        &before.rgba[i..i + 3]
    );
    assert!(
        before.rgba[i + 1].abs_diff(channel(56, 66)) <= 1,
        "mosaic y sample {:?}",
        &before.rgba[i..i + 3]
    );
    // A single fast swipe cuts each effect even with no move events.
    tool(o, Tool::Eraser);
    for px in [4, 8, 16, 32, 64, 16] {
        button(o, Control::Width(px));
        assert_eq!(o.line_bar.width(), px);
    }
    o.mouse_down(at(350, 14), false);
    o.mouse_up(at(350, 309));
    let wiped = o.output(Action::Copy, sel).unwrap();
    assert!(o.output(Action::Save, sel).unwrap().rgba == wiped.rgba);
    for y in [56, 156, 256] {
        let i = pixel(350, y);
        assert_eq!(&wiped.rgba[i..i + 3], &edit.rgba[i..i + 3]);
        for dx in [-11, 11] {
            let k = (i as isize + dx * 4) as usize;
            assert_eq!(&wiped.rgba[k..k + 3], &before.rgba[k..k + 3]);
        }
    }
    let handoff = o.output(Action::Edit, sel).unwrap();
    assert_eq!(
        handoff
            .marks
            .iter()
            .map(|m| (m.kind, m.width as i32))
            .collect::<Vec<_>>(),
        [("mosaic", 64), ("blur", 32), ("solid", 96), ("eraser", 16)]
    );
    png(
        &format!("win-mask-{scale}"),
        wiped.width,
        wiped.height,
        &wiped.rgba,
    );
    png(
        &format!("win-mask-clean-{scale}"),
        edit.width,
        edit.height,
        &edit.rgba,
    );
    if let Some(path) = std::env::var_os("CATHIDE_INK_SAMPLES") {
        let original = crate::encode_png(edit.width, edit.height, &edit.rgba).unwrap();
        let packet = crate::capture_packet(original, &handoff.marks, false).unwrap();
        std::fs::write(
            std::path::Path::new(&path).join(format!("win-mask-{scale}.bin")),
            packet,
        )
        .unwrap();
    }
    o.undo();
    assert!(before.rgba == o.output(Action::Copy, sel).unwrap().rgba);
    let source_before = o.src.pixels().to_vec();
    o.mouse_down(at(350, 14), false);
    o.mouse_move(at(350, 309));
    o.paint(target.dc);
    assert_eq!(o.drag_base.as_ref().map(|(r, _)| *r), Some(sel));
    let _ = GdiFlush();
    let preview = rgba_region(target.pixels(), o.w, sel);
    for y in [56, 156, 256] {
        let i = pixel(350, y);
        assert_eq!(&preview[i..i + 3], &edit.rgba[i..i + 3]);
        let k = i + 4 * 12;
        assert_eq!(&preview[k..k + 3], &wiped.rgba[k..k + 3]);
    }
    o.mouse_up(at(350, 309));
    assert!(o.drag_base.is_none());
    assert!(o.src.pixels() == source_before);
    assert!(wiped.rgba == o.output(Action::Copy, sel).unwrap().rgba);
    o.undo();
    o.layout_toolbar();
    tool(o, Tool::Mask);
    assert_eq!(o.line_bar.style.effect, MaskEffect::Solid);
    assert_eq!(o.line_bar.width(), 96);
    // A detached source (allocation failure) must fall back to opaque cover.
    o.masks = MaskSources::default();
    draw_marks(target.dc, 0, 0, sel, o.marks.iter(), &o.masks);
    let fallback = rgba_region(target.pixels(), o.w, sel);
    for y in [56, 156] {
        let i = pixel(235, y);
        assert_eq!(&fallback[i..i + 3], &[20, 20, 20]);
    }

    // A mask drawn after an erasure must fill the gap without covering
    // neighbouring ink. Later ink still goes on top of the new mask.
    o.reset_marks();
    o.layout_toolbar();
    tool(o, Tool::Pen);
    button(o, Control::Width(8));
    o.mouse_down(at(80, 130), false);
    o.mouse_up(at(600, 130));
    tool(o, Tool::Eraser);
    button(o, Control::Width(32));
    o.mouse_down(at(340, 60), false);
    o.mouse_up(at(340, 180));
    tool(o, Tool::Mask);
    button(o, Control::Effect(MaskEffect::Solid));
    button(o, Control::Width(64));
    o.mouse_down(at(250, 130), false);
    o.mouse_up(at(450, 130));
    let mixed = o.output(Action::Copy, sel).unwrap();
    let gap = pixel(340, 130);
    let side = pixel(292, 130);
    assert_eq!(&mixed.rgba[gap..gap + 3], &[20, 20, 20]);
    assert_eq!(mixed.rgba[side], 255);
    assert!(mixed.rgba[side + 1] < 65);
    tool(o, Tool::Pen);
    click(o, at(340, 130));
    let dot = o.output(Action::Save, sel).unwrap();
    assert_eq!(dot.rgba[gap], 255);
    assert!(dot.rgba[gap + 1] < 65);
    o.undo();
    assert!(mixed.rgba == o.output(Action::Copy, sel).unwrap().rgba);
    if let Some(path) = std::env::var_os("CATHIDE_INK_SAMPLES") {
        let clean = o.output(Action::Edit, sel).unwrap();
        let packet = crate::capture_packet(
            crate::encode_png(clean.width, clean.height, &clean.rgba).unwrap(),
            &clean.marks,
            false,
        )
        .unwrap();
        std::fs::write(
            std::path::Path::new(&path).join(format!("win-overlap-{scale}.bin")),
            packet,
        )
        .unwrap();
        png(
            &format!("win-overlap-{scale}"),
            mixed.width,
            mixed.height,
            &mixed.rgba,
        );
    }

    // A manual eraser never uncovers an automatic privacy cover.
    let pt = at(340, 130);
    o.privacy = Privacy::Covered {
        boxes: vec![RECT {
            left: pt.x - 5,
            top: pt.y - 5,
            right: pt.x + 6,
            bottom: pt.y + 6,
        }],
        after: o.marks.len(),
        partial: false,
    };
    o.masks = MaskSources::default();
    tool(o, Tool::Eraser);
    click(o, pt);
    for action in [Action::Copy, Action::Save, Action::Edit] {
        let masked = o.output(action, sel).unwrap();
        assert_eq!(&masked.rgba[gap..gap + 3], &[0, 0, 0]);
    }
}

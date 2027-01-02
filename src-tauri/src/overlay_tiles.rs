//! Original-resolution OCR for screenshots larger than the preview texture.
//! Pixels never accumulate between requests. Only row metadata and the small
//! erasure patches survive, plus a service image if AI vision is enabled.
use crate::detect::Rect;
use crate::translate::{self, Paragraph};
use serde_json::{json, Value};

pub fn style(rgba: &[u8], w: u32, h: u32, p: &Paragraph, origin: (u32, u32)) -> Value {
    let (dx, dy) = (origin.0 as f32, origin.1 as f32);
    let (bg, fg, busy) = translate::colours_of(rgba, w, h, &p.rect, p.row_h);
    let mut look = crate::erase::look(rgba, w, h, &p.rect, &p.lines, p.row_h, bg, fg);
    for row in &mut look.paper {
        row.area.x += dx;
        row.area.y += dy;
        if let Some(line) = &mut row.underline {
            line.x += dx;
            line.y += dy;
        }
    }
    let busy = busy && look.paper.is_empty();
    let patch = look.patch.as_ref().and_then(|pt| {
        crate::encode_png(pt.w as u32, pt.h as u32, &pt.rgba).ok().map(|png| json!({
            "x": pt.x as f32 + dx, "y": pt.y as f32 + dy, "w": pt.w, "h": pt.h, "png": translate::base64(&png)
        }))
    });
    let lines: Vec<_> = p.lines.iter().filter(|_| !p.vertical)
        .map(|r| [r.x + dx, r.y + dy, r.w, r.h]).collect();
    json!({
        "x": p.rect.x + dx, "y": p.rect.y + dy, "w": p.rect.w, "h": p.rect.h, "rows": p.rows,
        "rowH": p.row_h, "text": p.text, "bg": look.bg, "fg": look.fg, "busy": busy, "lines": lines,
        "bold": look.bold, "align": if p.tab { "center" } else { look.align.name() }, "patch": patch, "paper":look.paper
    })
}

pub fn read(mut rgba: Vec<u8>, w: u32, h: u32, origin: (u32, u32)) -> Result<Value, String> {
    if w.saturating_mul(h) > 16_777_216 { return Err("识别分段过大".into()); }
    let revision = translate::revision();
    let cfg = translate::config();
    crate::swap_rb(&mut rgba);
    let lines = crate::detect::read_lines(&rgba, w, h, crate::paddle::dir());
    let image = if cfg.provider == "custom" && cfg.ai_ocr && !lines.is_empty() {
        Some(translate::ai_image(&rgba, w, h)?)
    } else { None };
    crate::swap_rb(&mut rgba);
    let rows = translate::separate_labels(translate::isolated_rows(&lines), &rgba, w, h);
    let blocks = rows.iter().map(|row| style(&rgba, w, h, row, origin)).collect::<Vec<_>>();
    Ok(json!({ "blocks": blocks, "image": image, "revision": revision, "parallel": cfg.provider == "bilibili" }))
}

type BoxText = ([f32; 4], String, bool);
/// Group after seam reconciliation so the line after a hard tile cut can
/// still continue its paragraph. Return indices instead of re-sending PNGs.
pub fn plan(rows: Vec<BoxText>, requested: Option<&str>) -> Result<Value, String> {
    if rows.is_empty() { return Err("图里没有识别到文字".into()); }
    let mut indices = Vec::with_capacity(rows.len());
    let mut items = Vec::new();
    let mut vertical = Vec::new();
    for (i, ([x, y, w, h], text, column)) in rows.into_iter().enumerate() {
        let r = Rect { x, y, w, h };
        if column {
            vertical.push((Paragraph { rect: r, text, rows: 2, row_h: w, lines: vec![r], vertical: true, tab: false }, vec![i]));
        } else {
            indices.push(i);
            items.push((r, text));
        }
    }
    let mut paragraphs = translate::paragraphs_from_rows(&items, |p, rows| {
        (p, rows.iter().map(|&i| indices[i]).collect::<Vec<_>>())
    });
    paragraphs.extend(vertical);
    let texts: Vec<_> = paragraphs.iter().map(|(p, _)| p.text.clone()).collect();
    let (target, todo) = translate::work_for(&texts, requested)?;
    let groups = paragraphs.into_iter().map(|(p, ids)| {
        json!({ "indices": ids, "text": p.text, "x": p.rect.x, "y": p.rect.y,
            "width": p.rect.w, "height": p.rect.h, "rowH": p.row_h, "vertical": p.vertical })
    }).collect::<Vec<_>>();
    Ok(json!({ "groups": groups, "todo": todo, "target": target }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_boxes_keep_their_own_indices() {
        let r = [24., 8092., 240., 20.];
        let result = plan(vec![
            (r, "Ticket counter.".into(), false),
            (r, "入口".into(), true),
            (r, "Station exit.".into(), false),
        ], Some("zh")).unwrap();
        let groups = result["groups"].as_array().unwrap();
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0]["indices"], json!([0]));
        assert_eq!(groups[1]["indices"], json!([2]));
        assert_eq!(groups[2]["indices"], json!([1]));
    }

    #[test]
    fn across_seam_and_across_columns() {
        let result = plan(vec![
            ([20., 2030., 326., 19.], "This is a sentence that wraps at".into(), false),
            ([450., 2030., 80., 18.], "右栏".into(), false),
            ([21., 2055., 320., 19.], "the boundary between two tiles.".into(), false),
            ([20., 2100., 45., 19.], "2026".into(), false),
        ], Some("zh")).unwrap();
        let groups = result["groups"].as_array().unwrap();
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0]["indices"], json!([0, 2]));
        assert_eq!(groups[0]["height"], 44.);
        assert_eq!(result["todo"], json!([0]));
    }

    #[test]
    fn absolute_coordinates_apply_to_patch_and_baseline() {
        let r = Rect { x: 18., y: 18., w: 68., h: 20. };
        let p = Paragraph { rect: r, text: "Test".into(), rows: 1, row_h: 21., lines: vec![r], vertical: false, tab: false };
        let mut pixels = vec![255; 128 * 64 * 4];
        for y in 19..36 {
            for x in (20..85).step_by(4) { let offset = (128*y+x)*4; pixels[offset..offset+3].fill(15); }
        }
        let local = style(&pixels, 128, 64, &p, (0,0));
        let placed = style(&pixels, 128, 64, &p, (19_200, 92_300));
        assert_eq!(placed["x"], 19_218.);
        assert_eq!(placed["lines"][0][1], 92_318.);
        if let Some(x) = local["patch"]["x"].as_f64() {
            assert_eq!(placed["patch"]["x"], x + 19_200.);
            assert_eq!(placed["patch"]["png"], local["patch"]["png"]);
        }
        for y in 37..39 {
            for x in 18..86 {
                pixels[(128 * y + x) * 4..(128 * y + x) * 4 + 3].fill(15);
            }
        }
        let larger = Rect { h: 22., ..r };
        let p = Paragraph { rect: larger, lines: vec![larger], ..p };
        let placed = style(&pixels, 128, 64, &p, (19_200, 92_300));
        assert_eq!(placed["paper"][0]["area"]["x"], 19_218.);
        assert_eq!(placed["paper"][0]["underline"]["y"], 92_337.);
    }
}

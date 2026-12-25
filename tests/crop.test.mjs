import assert from "node:assert/strict";
import test from "node:test";
import { adjustCrop, pixelCrop, isFullCrop, cropPage, FULL_CROP, fittedCrop, rotateCropCW, sameCrop, sampleBounds } from "../src/lib/crop.ts";
import { StrokeVertices } from "../src/lib/strokes.ts";
import { kept, trimEdge, trimVisible } from "../src/lib/long.ts";
import { clearMarks, commitCrop, commitMarks, hasStep, step } from "../src/lib/history.ts";

test("undo and redo follow crops, rotation and redaction groups in application order", () => {
  const mask = { group: 7 }, other = { group: 7 }, pen = {};
  const a = { x: 0.1, y: 0.3, w: 0.8, h: 0.5 };
  const b = rotateCropCW(a);
  const p = { crop: FULL_CROP, rotation: 0, ...commitMarks([mask]) };
  Object.assign(p, commitCrop(p, a, 0));
  Object.assign(p, commitCrop(p, b, 1));
  Object.assign(p, commitMarks([mask, other, other]));
  Object.assign(p, commitMarks([...p.strokes, pen]));
  const states = [[3, b, 1], [1, b, 1], [1, a, 0], [1, FULL_CROP, 0], [0, FULL_CROP, 0]];
  function move(forward, [n, crop, angle]) {
    assert.ok(hasStep(p, forward));
    Object.assign(p, step(p, forward));
    assert.deepEqual([p.strokes.length, p.crop, p.rotation], [n, crop, angle]);
    if (n) assert.equal(p.strokes[0], mask);
  }
  for (const s of states) move(false, s);
  assert.equal(hasStep(p, false), false);
  for (const s of [...states.slice(0, -1).reverse(), [4, b, 1]]) move(true, s);
  assert.equal(hasStep(p, true), false);
  assert.equal(p.strokes.at(-1), pen);
});

test("crop-only undo is per page, new edits branch, and clearing marks is reversible", () => {
  const blank = { crop: FULL_CROP, rotation: 0, ...commitMarks([]) };
  const a = { x: 0, y: 0.8, w: 1, h: 0.2 };
  const p = { ...blank, ...commitCrop(blank, a, 0) };
  assert.equal(hasStep(p, false), true);
  assert.equal(hasStep(blank, false), false);
  Object.assign(p, step(p, false));
  assert.equal(p.crop, FULL_CROP);
  assert.ok(hasStep(p, true));
  Object.assign(p, commitMarks([{ tool: "pen" }]));
  assert.equal(step(p, true), null);
  Object.assign(p, commitCrop(p, a, 0));
  assert.deepEqual(Object.keys(p.crops[0]).sort(), ["count", "crop", "rotation"]);
  const marks = p.strokes;
  Object.assign(p, clearMarks(p));
  assert.equal(p.strokes.length, 0);
  assert.equal(p.crop, a);
  Object.assign(p, step(p, false));
  assert.equal(p.strokes, marks);
  Object.assign(p, step(p, false));
  assert.equal(p.crop, FULL_CROP);
  assert.equal(p.strokes, marks);
});

test("free crop moves one edge only, including after rotation", () => {
  for (const [w, h] of [[3072, 15804], [15804, 3072], [320, 100000], [960, 540]]) {
    const shift = (e, x, y) => adjustCrop(FULL_CROP, e, x, y, null, w, h);
    assert.deepEqual(shift("l", .25, .34), { x: .25, y: 0, w: .75, h: 1 });
    assert.deepEqual(shift("r", -.25, -.26), { x: 0, y: 0, w: .75, h: 1 });
    assert.deepEqual(shift("t", .67, .25), { x: 0, y: .25, w: 1, h: .75 });
    assert.deepEqual(shift("b", .2, -.25), { x: 0, y: 0, w: 1, h: .75 });
  }
  const left = adjustCrop(FULL_CROP, "l", .25, .5, null, 4000, 800);
  assert.deepEqual(sampleBounds(800, 4000, 1, left), {x: 0, y: 0, right: 800, bottom: 3000});
});

test("fixed aspect and all four corners stay in bounds even on very long images", () => {
  for (const [w, h] of [[3072, 15804], [320, 100000], [100000, 320], [1280, 720]]) {
    for (const r of [1, 4/3, 16/9, w/h]) {
      const start = fittedCrop(FULL_CROP, r, w, h);
      let rotated = start;
      for (let i = 0; i < 4; ++i) rotated = rotateCropCW(rotated);
      assert.ok(sameCrop(rotated, start));
      for (const edge of ["l", "r", "t", "b", "tl", "tr", "bl", "br"]) {
        for (const delta of [-1, -.07, 0, .26, 1]) {
          const c = adjustCrop(start, edge, delta, -delta, r, w, h);
          assert.ok(c.x >= 0 && c.y >= 0 && c.w > 0 && c.h > 0);
          assert.ok(c.x + c.w <= 1.000001 && c.y + c.h <= 1.000001);
          assert.ok(Math.abs((c.w * w) / (c.h * h) - r) < 1e-6);
          if (!delta) assert.ok(sameCrop(c, start));
        }
      }
    }
  }
});

test("trimming a whole long screenshot keeps every seam and is reversible", () => {
  const initial = { left: 0, right: 3072, top: 0, bottom: 15804, cuts: [[6464,7252]] };
  const trim = (s, e, d) => trimEdge(s, e, d, 3072, 15804);
  const both = trim(trim(initial, "left", 320.2), "right", -192.1);
  assert.equal(both.right - both.left, 2560);
  assert.deepEqual(kept(both), [[0,6464], [7252,15804]]);
  assert.deepEqual(trim(trim(both, "left", -9999), "right", 9999), initial);
  assert.equal(trim(both, "right", -9999).right, 344);
  assert.equal(trim(both, "left", 9999).left, 2856);
  assert.equal(trim(both, "top", 9999).top, 6440);
  assert.equal(trim(both, "bottom", -9999).bottom, 7276);
  assert.deepEqual(kept({...both,cuts:[]}), [[0,15804]]);
});

test("a tiny remaining row or narrow source cannot be trimmed away", () => {
  const s = {left: 0, right: 12, top: 0, bottom: 100000, cuts: [[1,99999]]};
  for (const [edge,delta] of [["left",7],["right",-7],["top",40],["bottom",-40]]) {
    assert.deepEqual(trimEdge(s, edge, delta, 12, 100000), s);
  }
});

test("a 50px region and even a 1px top trim survive on a 100k image", () => {
  const box = adjustCrop(FULL_CROP, "b", 0, -0.9995, null, 1000, 100000);
  assert.equal(sampleBounds(1000, 100000, 0, box).bottom, 50);
  assert.ok(!isFullCrop({ ...FULL_CROP, h: .99999 }));
});

test("long crop can set two endpoints a page at a time and replace them", () => {
  const first = { x: 0, y: .2, w: 1, h: .1 };
  const last = { ...first, y: .8 };
  const begin = cropPage({ ...FULL_CROP, x: .2, w: .6 }, first, "above");
  const range = cropPage(begin, last, "below");
  assert.deepEqual(sampleBounds(1000, 10000, 0, range), { x: 200, y: 2000, right: 800, bottom: 9000 });
  assert.deepEqual(cropPage(range, last, "screen"), last);
  assert.equal(cropPage(last, first, "below").y, 0);
});

test("trimming the stitched preview crosses multiple hidden ranges in either direction", () => {
  const page = { left: 0, right: 2310, top: 0, bottom: 17994, cuts: [[100,500],[600,650]] };
  const trim = (s, e, d) => trimVisible(s, e, d, 2310, 17994);
  const start = trim(page, "top", 255);
  assert.deepEqual(kept(start), [[705,17994]]);
  assert.deepEqual(trim(start, "top", -255), page);
  const end = trim(page, "bottom", 100 - 17544);
  assert.deepEqual(kept(end), [[0,100]]);
  assert.deepEqual(trim(end, "bottom", 99999), page);
});

test("rotation uses the same original rows as the crop displayed in the title", () => {
  const w = 648, h = 18000;
  let c = { x: 1 / 3, y: 1 / 4, w: 1 / 3, h: 1 / 6 };
  for (let r = 0; r < 4; ++r) {
    const px = pixelCrop(w, h, r, c);
    assert.equal(px.first, 4500);
    assert.equal(px.end, 7500);
    assert.equal(px.width, r % 2 ? 3000 : 216);
    assert.equal(px.height, r % 2 ? 216 : 3000);
    c = rotateCropCW(c);
  }
  const bottom = pixelCrop(640, 100000, 0, { x: 0, y: .99999, w: 1, h: .00001 });
  assert.equal(bottom.first, 99999);
  assert.equal(bottom.height, 1);
});

test("brush, arrow, eraser and solid cover keep their coordinates across strip boundaries", () => {
  const local = new StrokeVertices(), reference = new StrokeVertices();
  for (const tool of ["mosaic", "pen", "arrow", "eraser"]) {
    const stroke = { tool, points: [[5, 2040], [10, 2053], [15, 2064]], diameter: 15 };
    const shifted = { ...stroke, points: [[5, -8], [10, 5], [15, 16]] };
    const used = local.pack([stroke], 1, 1, 2048);
    assert.ok(used >= 16);
    assert.equal(used, reference.pack([shifted], 1, 1, 0));
    assert.deepEqual(local.data.slice(0, used), reference.data.slice(0, used));
    assert.equal(stroke.points[0][1], 2040);
    assert.equal(stroke.diameter, 15);
  }
  const cover = { tool: "rectangle", effect: "solid", points: [], rect: { x: 25, y: 1995, w: 320, h: 100 } };
  assert.equal(local.pack([cover], 1, 1, 2048), 8);
  assert.deepEqual([...local.data.slice(0, 4)], [25, -53, 345, 47]);
  assert.equal(cover.rect.y, 1995);
});

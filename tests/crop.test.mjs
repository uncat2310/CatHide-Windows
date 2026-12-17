import assert from "node:assert/strict";
import test from "node:test";
import { adjustCrop, FULL_CROP, fittedCrop, rotateCropCW, sameCrop, sampleBounds } from "../src/lib/crop.ts";
import { kept, trimEdge } from "../src/lib/long.ts";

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

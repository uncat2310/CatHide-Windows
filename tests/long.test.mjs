import assert from "node:assert/strict";
import test from "node:test";
import { kept, longBrush, readingScale, visibleRows } from "../src/lib/long.ts";

test("an end trim never reveals rows hidden by a later cut", () => {
  assert.deepEqual(kept({top: 21, bottom: 80, cuts: [[99, 112], [0, 10]]}), [[21,80]]);
});

test("unordered and intersecting cuts in a 100k screenshot", () => {
  const cuts = [[81234, 90000], [300, 800], [799, 1100], [20, 120], [99999, 100000]];
  assert.deepEqual(kept({top: 75, bottom: 100000, cuts}), [[120,300], [1100,81234], [90000,99999]]);
});

test("cutting everything is detectable and one remaining row survives", () => {
  assert.deepEqual(kept({top: 0, bottom: 100, cuts: [[0,100]]}), []);
  assert.deepEqual(kept({top: 0, bottom: 100, cuts: [[1,100]]}), [[0,1]]);
});

test("a 100k-row capture starts at reading width and pans to the last original row", () => {
  const scale = readingScale(1200, 177, 1080 / 177);
  assert.equal(scale * 177, 1152);
  const top = visibleRows(100000, 16384, 0, 68, scale, 780);
  assert.equal(top.first, 0);
  assert.ok(top.last > 600 && top.last < 700);
  const bottom = visibleRows(100000, 16384, 0, 692 - 16384 * scale, scale, 780);
  assert.equal(bottom.last, 100000);
  assert.ok(bottom.first > 99000);
});

test("new marks keep their screen diameter regardless of zoom or overview size", () => {
  for (const zoom of [0.3, 1, 2, 4, 8, 12]) {
    const scale = zoom * 177 / 1080;
    assert.ok(Math.abs(longBrush(36, scale) * scale - 36) < 1e-8);
  }
});

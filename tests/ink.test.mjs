import test from "node:test";
import assert from "node:assert/strict";
import { residentImages, INK_PRESETS, ERASER_PRESETS, clampInk, clampBrush, inkPixels } from "../src/lib/model.ts";
import { arrowGesture, arrowParts, arrowSteps, strokeLayers, stripPlan, StrokeVertices } from "../src/lib/strokes.ts";
import { decodeCapture } from "../src/lib/capture.ts";

const a = [50, 150], tip = [350, 150], box = { x: 0, y: 0, right: 400, bottom: 300 };

test("pixel widths and previous preferences on normal and tall images", () => {
  assert.deepEqual(INK_PRESETS, [1, 2, 3, 5, 8]);
  assert.equal(clampInk(-3), 1);
  assert.equal(clampInk(45), 32);
  assert.equal(clampInk(3.7), 4);
  assert.equal(inkPixels(null, 2200, 1600, "pen"), 3);
  assert.equal(inkPixels(null, 2200, 1600, "arrow"), 2);
  assert.equal(inkPixels("medium", 2200, 1600, "arrow"), 10);
  assert.equal(inkPixels("medium", 2200, 16000, "pen"), 10);
});

test("drag chooses the side, clicks produce a natural bend and straight arrows remain straight", () => {
  const straight = arrowGesture(a, false, box);
  straight([150, 260]);
  assert.deepEqual(straight(tip), [a, tip]);
  const auto = arrowGesture(a, true, box)(tip);
  assert.deepEqual(auto, [a, [155, 72], tip]);
  for (const dir of [1, -1]) {
    const drag = arrowGesture(a, true, box);
    drag([200, 150 + dir * 80]);
    const p = drag(tip);
    assert.deepEqual(p[0], a);
    assert.deepEqual(p[2], tip);
    assert.ok((p[1][1] - 150) * dir > 40);
    const { shaft, tip: end } = arrowParts(p, 2), base = shaft.at(-1);
    assert.ok(Math.abs((end[0] - base[0]) * (end[1] - p[1][1]) - (end[1] - base[1]) * (end[0] - p[1][0])) < 1e-6);
    assert.equal(shaft.length, arrowSteps(p) + 1);
  }
});

test("bends ignore pauses and sampling frequency, including at the crop boundary", () => {
  const coarse = arrowGesture(a, true, box), fine = arrowGesture(a, true, box);
  coarse([200, 90]);
  for (let i = 0; i <= 15; i++) {
    fine([50 + i * 10, 150 - i * 4]);
    fine([50 + i * 10, 150 - i * 4]);
  }
  assert.ok(Math.abs(coarse(tip)[1][1] - fine(tip)[1][1]) < 1e-6);
  const c = arrowGesture([10, 1], true, box)([430, 1]);
  assert.ok(c[1][1] > 3 && c[1][1] <= box.bottom);
  assert.deepEqual(c[2], [400, 1]);
  assert.equal(arrowSteps([[0, 1], [0, 30], [150000, 0]]), 96);
});

test("head scales with width and a short thick arrow still points to its target", () => {
  for (let width = 1; width <= 32; width++) {
    const parts = arrowParts([a, tip], width);
    assert.equal(parts.width, width);
    assert.equal(parts.tip[0] - parts.left[0], width * 5);
    assert.equal(parts.left[1] - parts.right[1], width * 5);
    assert.deepEqual(parts.tip, tip);
  }
  const short = arrowParts([[0, 0], [8, 0]], 32);
  assert.ok(short.width < 3 && short.shaft.at(-1)[0] > 3);
});

test("edit handoff retains exact per-stroke widths and the quadratic control point", () => {
  const curve = arrowGesture(a, true, box)(tip);
  const marks = [{ kind: "arrow", points: [a, tip], width: 1 },
    { kind: "pen", points: [[33, 87]], width: 12 },
    { kind: "arrow", points: curve, width: 7 }];
  const meta = new TextEncoder().encode(JSON.stringify(marks));
  const packet = new Uint8Array(meta.length + 12);
  packet.set(meta, 8);
  new DataView(packet.buffer).setUint32(meta.length + 8, meta.length, true);
  const { strokes } = decodeCapture(packet.buffer);
  assert.deepEqual(strokes.map((s) => s.diameter), [1, 12, 7]);
  assert.deepEqual(strokes.map((s) => s.points), marks.map((m) => m.points));
});

test("masking and local erasure survive native handoff in order", () => {
  assert.deepEqual(ERASER_PRESETS, [4, 8, 16, 32, 64]);
  assert.equal(clampBrush(-1), 1);
  assert.equal(clampBrush(139), 120);
  const decode = (marks) => {
    const meta = new TextEncoder().encode(JSON.stringify(marks));
    const packet = new Uint8Array(meta.length + 12);
    packet.set(meta, 8);
    new DataView(packet.buffer).setUint32(meta.length + 8, meta.length, true);
    return decodeCapture(packet.buffer).strokes;
  };
  const marks = ["mosaic", "solid", "blur", "eraser"].map((kind, i) =>
    ({ kind, points: [a, tip], width: [64, 96, 32, 16][i] }));
  const strokes = decode(marks);
  assert.deepEqual(strokes.map(s => s.tool), ["mosaic", "mosaic", "mosaic", "eraser"]);
  assert.deepEqual(strokes.slice(0, 3).map(s => s.effect), ["mosaic", "solid", "blur"]);
  assert.deepEqual(strokes.slice(0, 3).map(s => s.granularity), ["medium", "fine", "medium"]);
  assert.deepEqual(strokes.map(s => s.diameter), [64, 96, 32, 16]);
  for (const patch of [{ kind: "unknown" }, { width: 0 }, { points: [] }, { points: [[20, null]] }]) {
    assert.throws(() => decode([{ ...marks[0], ...patch }]));
  }
});

import { draggedIndex } from "../src/lib/segmentDrag.ts";

test("tool drag preview follows the held lens through all tools at every editor scale", () => {
  for (const scale of [0.8, 0.9, 1, 1.25, 1.5, 2]) {
    const step = 58 * scale;
    for (const origin of [0, 1, 2, 3, 4]) {
      for (const i of [0, 1, 2, 3, 4, 3, 0]) {
        for (const delta of [-0.49, 0, 0.49]) {
          assert.equal(draggedIndex(origin, (i - origin + delta) * step, step, 5), i);
        }
      }
    }
    assert.equal(draggedIndex(2, -1000, step, 5), 0);
    assert.equal(draggedIndex(2, 1000, step, 5), 4);
  }
});

test("strip planning keeps spanning strokes, control hulls, arrow wings and chronological erasing", () => {
  const pen = { tool: "pen", diameter: 6, points: [[0, 500], [55, 4800]] };
  const far = { ...pen, points: [[30, 9000]], color: "blue" };
  const eraser = { ...pen, points: [[60, 2050]], tool: "eraser" };
  const curved = { ...pen, tool: "arrow", points: [[0, 1950], [44, 2300], [200, 1950]] };
  const wing = { ...pen, tool: "arrow", diameter: 8, points: [[10, 2035], [110, 2035]] };
  const cover = { tool: "rectangle", effect: "solid", granularity: "fine", diameter: 0,
    rect: { x: 4, y: 2012.25, w: 300, h: 42 }, points: [] };
  const page = [eraser, cover, pen, far, pen, eraser, curved, wing];
  const first = stripPlan(page, 10000)(2048, 200);
  assert.deepEqual(first.masks, [[cover], [eraser]]);
  assert.deepEqual(first.ink, [[pen], [pen], [eraser], [curved, wing]]);
  assert.deepEqual(stripPlan(page, 10000)(6000, 100), { masks: [], ink: [] });
  assert.deepEqual(stripPlan(page, 10000)(0, 10000), strokeLayers(page));
  assert.equal(first.ink[0][0].points, pen.points, "strip lookup must not copy point arrays");
  assert.deepEqual(cover.rect, { x: 4, y: 2012.25, w: 300, h: 42 });
});

test("active points extend between frames and fractions survive high offsets and independent scaling", () => {
  const vertices = new StrokeVertices();
  const points = [[3.125, 99998.375]];
  const brush = { tool: "mosaic", points, diameter: 5 };
  assert.equal(vertices.pack([brush], 0.5, 0.75, 99998), 8);
  const buffer = vertices.data;
  points.push([7, 99999.25], [11, 99999.5]);
  assert.equal(vertices.pack([brush], 0.5, 0.75, 99998), 16);
  assert.equal(buffer, vertices.data);
  assert.deepEqual([...buffer.slice(0, 4)], [1.5625, 0.28125, 3.5, 0.9375]);
  assert.equal(buffer[11], 1.125);
  const tooShort = { ...brush, tool: "arrow", points: [points[0]] };
  assert.equal(vertices.pack([tooShort], 1, 1, 0), 0, "do not submit vertices from a previous stroke");
});

test("resident source textures leave room for the current page even on very long captures", () => {
  const pages = [0, 1, 2, 3].map(i => ({ id: String(i), texWidth: 1920, texHeight: 1080, tex: true }));
  assert.deepEqual([...residentImages(pages, -1)], []);
  assert.deepEqual([...residentImages(pages, 1)], ["1", "2", "0"]);
  pages[0].tex = false;
  assert.deepEqual([...residentImages(pages, 1)], ["1", "2"]);
  for (const p of pages) p.texHeight = 11520;
  assert.deepEqual([...residentImages(pages, 2)], ["2"]);
  pages[2].texWidth = 3840;
  assert.deepEqual([...residentImages(pages, 2)], ["2"]);
  pages[2].texHeight = 256;
  assert.deepEqual([...residentImages(pages, 2)], ["2", "3"]);
});

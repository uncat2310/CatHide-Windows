import assert from "node:assert/strict";
import test from "node:test";
import { decodeCapture, originalCapture, preferredFormat } from "../src/lib/capture.ts";

const png = new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10, 0, 1, 255]);

function packet(marks) {
  const data = new TextEncoder().encode(JSON.stringify(marks));
  const bytes = new Uint8Array(png.length + data.length + 4);
  bytes.set(png);
  bytes.set(data, png.length);
  new DataView(bytes.buffer).setUint32(bytes.length - 4, data.length, true);
  return bytes.buffer;
}

test("a screenshot defaults to PNG even after exporting a JPEG", () => {
  assert.equal(preferredFormat(true, "jpeg"), "png");
  assert.equal(preferredFormat(undefined, "jpeg"), "jpeg");
  assert.equal(preferredFormat(undefined, null), "png");
});

test("capture metadata stays out of the PNG and marks retain their order", () => {
  const points = [[5, 7], [11, 19]];
  const marks = ["blur", "pen", "arrow", "eraser"].map((kind) => ({ kind, points, width: 12 }));
  const result = decodeCapture(packet(marks));
  assert.deepEqual(result.png, png);
  assert.deepEqual(result.strokes.map((s) => s.tool), ["mosaic", "pen", "arrow", "eraser"]);
  assert.equal(result.strokes[0].effect, "blur");
  assert.deepEqual(result.strokes[0].points, points);
  assert.equal(result.strokes[0].diameter, 12);
  assert.deepEqual(decodeCapture(packet([])).strokes, []);
});

test("incomplete packets cannot fall back to unredacted pixels", () => {
  const data = packet([{ kind: "blur", points: [[5, 7]], width: 12 }]);
  assert.throws(() => decodeCapture(data.slice(0, -1)));
  assert.throws(() => decodeCapture(new ArrayBuffer(3)));
});

test("only an unchanged native shot can skip the renderer, including a 30,000-row shot", async () => {
  const item = { capture: true, height: 30000, texHeight: 16384, source: new Blob([png]), strokes: [],
    crop: { x: 0, y: 0, w: 1, h: 1 }, rotation: 0 };
  const source = originalCapture(item, "png", false);
  assert.equal(source, item.source);
  assert.deepEqual(new Uint8Array(await source.arrayBuffer()), png);
  assert.equal(originalCapture(item, "jpeg", false), null);
  assert.equal(originalCapture(item, "png", true), null);
  for (const edit of [{ capture: false }, { rotation: 1 }, { strokes: [{ tool: "mosaic" }] },
    { crop: { ...item.crop, h: 29999 / 30000 } }]) {
    assert.equal(originalCapture({ ...item, ...edit }, "png", false), null);
  }
});

test("a short stitched page keeps its reading mode and cannot omit the marks list", () => {
  assert.equal(decodeCapture(packet({ scroll: true, marks: [] })).scroll, true);
  assert.equal(decodeCapture(packet([])).scroll, false);
  assert.throws(() => decodeCapture(packet({ scroll: true })));
});

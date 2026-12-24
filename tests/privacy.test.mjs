import assert from "node:assert/strict";
import test from "node:test";
import { quickBoxes, suggestions, suggestionStroke } from "../src/lib/sensitive.ts";

const box = { x: 30.4, y: 26.5, w: 150.2, h: 25.1 };
const line = (text, rect = box) => ({ words: [{ text, rect }] });

test("quick masks use the editor's rules, drop duplicate OCR and cover edges outwards", () => {
  const phone = line("13800138000");
  const data = { lines: [phone, phone], codes: [] };
  assert.deepEqual(suggestions(data).map(s => s.kind), ["phone"]);
  const [[left, top, right, bottom]] = quickBoxes(data);
  assert.ok(left <= 21 && top <= 22 && right >= 190 && bottom >= 56);
});

test("code-only screenshots need no language pack and can touch an edge", () => {
  const data = { lines: [], codes: [{kind:"qr", rect:{ x:0, y:1, w:50, h:60 }}] };
  assert.deepEqual(quickBoxes(data), [[-3, -2, 53, 64]]);
  assert.deepEqual(quickBoxes({ lines: [], codes: [] }), []);
});

test("do not invent masks for an ordinary heading", () => {
  assert.deepEqual(quickBoxes({ lines: [line("今天的天气很好")], codes: [] }), []);
});

test("the editor covers the same full email pixels as quick capture, including on scaled images", () => {
  const data = { lines: [line("demo@example.com")], codes: [] };
  const [hit] = suggestions(data);
  const [edges] = quickBoxes(data);
  assert.equal(hit.kind, "email");
  assert.deepEqual(edges, [20, 21, 191, 57]);
  const item = { width: 600, height: 162, texWidth: 300, texHeight: 100 };
  const { rect } = suggestionStroke(hit, item, "solid", "medium", 1);
  assert.deepEqual(rect, { x: 40, y: 34, w: 342, h: 59 });
});

import assert from "node:assert/strict";
import test from "node:test";
import { matchAcrossLines, quickBoxes, scanRemaining, suggestions, suggestionStroke } from "../src/lib/sensitive.ts";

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

test("multi-column forms retain the closest value when OCR rows cross a band edge", () => {
  const lines = [], codes = [];
  for (let i = 0; i < 80; i++) {
    const box = { x: 0, y: i * 80 - 2, w: 40, h: 20 };
    lines.push(line("姓名", box), line("李四", { ...box, x: 100, y: box.y + 4 }), line("张三", { ...box, x: 160, y: box.y + 2 }));
    codes.push({ kind: "qr", rect: box }, { kind: "qr", rect: { ...box, y: box.y + 4 } });
  }
  const hits = suggestions({ lines: lines.reverse(), codes });
  assert.equal(hits.filter(h => h.kind === "code").length, 80);
  // Independent, standalone Chinese names are also valid masks, even in the next column.
  assert.equal(hits.filter(h => h.kind === "name").length, 160);
  assert.deepEqual(matchAcrossLines(lines).map(h => h.text), Array(80).fill("李四"));
});

test("repeated recognition resets global regex offsets, even after surrogate pairs", () => {
  const text = "📱 13800138000 13912345678";
  const rect = { x: 0, y: 0, w: Array.from(text).length * 10, h: 16 };
  for (let i = 0; i < 3; i++) {
    const hits = suggestions({ lines: [line(text, rect)], codes: [] });
    assert.deepEqual(hits.map(h => [h.text, h.rect.x]), [["13800138000", 20], ["13912345678", 140]]);
  }
});

test("separate phone cells can be toggled independently while order numbers stay covered", () => {
  const digits = ["13800138000", "13912345678"];
  const words = digits.map((text, i) => ({ text, rect: { x: i * 200, y: 0, w: 100, h: 16 } }));
  assert.deepEqual(suggestions({ lines: [{ words }], codes: [] }).map(h => h.kind), ["phone", "phone"]);
  const label = { text: "Other", rect: {x: -40, y: 0, w: 48, h: 16} };
  assert.deepEqual(suggestions({ lines: [{ words: [label, ...words] }], codes: [] }).map(h => h.text), digits);
  const value = digits.join(" ");
  assert.deepEqual(suggestions({ lines: [line("订单号：" + value)], codes: [] }).map(h => h.text), [value]);
});

test("multi-page masking excludes the active page and never claims a failed or cancelled scan succeeded", async () => {
  const pages = ["a", "b", "c", "d"].map(id => ({ id }));
  for (const mode of ["success", "failed", "cancel", "warning"]) {
    const accepted = [], numbers = [];
    let stopped = false;
    const message = await scanRemaining(pages, "b", () => stopped, async (p, number) => {
      numbers.push(number);
      if (p.id === "c" && mode === "failed") throw Error("invalid page");
      if (p.id === "c" && mode === "cancel") stopped = true;
      return { list: [], warning: mode === "warning" && number === 1 ? "unavailable" : null };
    }, p => accepted.push(p.id));
    const partial = mode === "failed" || mode === "cancel";
    assert.deepEqual(numbers, partial ? [1, 3] : [1, 3, 4]);
    assert.deepEqual(accepted, partial ? ["a"] : ["a", "c", "d"]);
    if (mode === "success") assert.equal(message, null);
    if (mode === "failed") assert.match(message, /第 3 页识别失败/);
    if (mode === "warning") assert.match(message, /增强识别/);
    if (mode === "cancel") assert.match(message, /已停止/);
  }
});

test("protect labelled one-time codes without masking status and postal codes", () => {
  const detect = text => suggestions({ lines: [line(text)], codes: [] });
  for (const s of ["验证码：527198", "OTP 527198", "Your verification code is 527198.", "Code 527198"]) {
    assert.deepEqual(detect(s).map(h => [h.kind, h.text]), [["otp", "527198"]]);
  }
  for (const s of ["Status code 404", "ZIP code 527198", "Code 12", "527198", "验证码 123456789"]) {
    assert.ok(!detect(s).some(h => h.kind === "otp"));
  }
  assert.equal(detect("CVV: 125")[0].kind, "card");
  assert.equal(detect("杭州市示例小学")[0].kind, "org");
});

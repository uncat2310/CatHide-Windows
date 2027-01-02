import assert from "node:assert/strict";
import test from "node:test";
import { backgrounds, decodePatches, fitAll, fitBlock, FONT, releasePatches } from "../src/lib/inplace.ts";

// Deterministic font metrics. Exercise the same wrapping and layout code as WebView2.
globalThis.OffscreenCanvas = class {
  getContext() {
    return { measureText(text) { return { width: Array.from(text).length * parseFloat(this.font.replace("bold ", "")) * 0.59 }; } };
  }
};
function row(i) {
  const x = i % 3 * 180, y = Math.floor(i / 3) * 46, w = 62 + i * 67 % 93, h = [17, 20, 21, 19, 23, 24, 20][i % 7];
  return { x, y, w, h, rowH: h, rows: 1, bold: i % 8 === 0, lines: [[x, y, w, h]], align: "left" };
}

test("a centred headline keeps three baselines and independent underline bounds", () => {
  const lines = [[286, 56, 1657, 132], [245, 164, 1762, 135], [520, 276, 1205, 133]];
  const paper = lines.map(([x, y, w], i) => ({
    area: { x, y: y + 21, w, h: 87 },
    underline: { y: 158 + 108 * i, h: 9 },
  }));
  const b = { ...row(0), x: 245, y: 56, w: 1762, h: 353, rows: 3, rowH: 135, align: "center", lines, paper };
  const text = "列车时刻表公布后，铁路部门将于下周一调整多条线路的运营时间";
  const fit = fitBlock(b, text);
  assert.equal(fit.mode, "rows");
  assert.equal(fit.lines.length, 3);
  assert.equal(fit.lines.join(""), text);
  for (const [i, line] of fit.lines.entries()) {
    assert(!/^[，。！？]/u.test(line));
    assert(fit.lineY[i] + fit.size / 2 < paper[i].underline.y);
    if (i > 0) assert(fit.lineY[i] - fit.size / 2 > paper[i - 1].underline.y + 9);
  }
  assert.deepEqual(backgrounds(b, fit).map(({ f }) => f), paper.map(r => r.area));
});

test("streaming chunks, missing rows and retries preserve the final layout", () => {
  for (const n of [0, 1, 76, 1024]) {
    const blocks = Array.from({ length: n }, (_, i) => row(i));
    const text = blocks.map((_, i) => ["Exit", "The last train to the airport", null, "站台", "10:15", "临时入口"][i % 6]);
    const expected = fitAll(blocks, text, undefined, 540);
    let prev;
    for (const end of [6, 25, n]) {
      const translated = text.map((s, i) => i < end ? s : null);
      const fits = fitAll(blocks, translated, prev, 540, FONT, true);
      prev = { blocks, translated, fits, font: FONT, status: "translating", width: 540 };
    }
    assert.deepEqual(fitAll(blocks, text, prev, 540), expected);
    assert.deepEqual(fitAll(blocks, text, prev, 430), fitAll(blocks, text, undefined, 430));
  }
});

test("the active rows constrain both sides, including overlapping columns in reverse order", () => {
  const blocks = Array.from({ length: 80 }, (_, i) => row(i)).reverse();
  const text = blocks.map(() => "A-long-unbroken-caption-1234");
  const actual = fitAll(blocks, text, undefined, 600, FONT, true);
  const expected = blocks.map((b, i) => {
    let right = Math.min(600, b.x + b.w + Math.max(b.w * .6, b.rowH * 4));
    for (const o of blocks) {
      const overlap = Math.min(b.y + b.h, o.y + o.h) - Math.max(b.y, o.y);
      if (o !== b && o.x >= b.x + b.w * .5 && overlap > .3 * Math.min(b.h, o.h)) right = Math.min(right, o.x - b.rowH * .4);
    }
    return fitBlock(b, text[i], right);
  });
  assert.deepEqual(actual, expected);
});

test("a translated word wraps without breaking emoji or combining marks", () => {
  const unit = "👨‍👧e\u0301";
  const block = { ...row(0), rows: 2, lines: [], w: 21 };
  const layout = fitBlock(block, unit.repeat(16), 21);
  assert.equal(layout.lines.join(""), unit.repeat(16));
  assert(layout.lines.every(s => /^(👨‍👧|e\u0301)+$/u.test(s)));
});

test("only the backgrounds of translated paragraphs are decoded for export", async () => {
  const patch = () => ({ patch: { png: "AID/" } });
  const blocks = [patch(), { backgrounds: [patch(), patch()] }, patch(), { backgrounds: [patch()] }];
  let count = 0, closed = 0;
  globalThis.createImageBitmap = async () => {
    count++;
    return { close: () => closed++ };
  };
  try {
    await decodePatches(blocks, () => true, [null, "车站", "", null]);
    assert.equal(count, 2);
    assert(blocks[1].backgrounds.every(b => b.bitmap));
    releasePatches(blocks);
    assert.equal(closed, count);
  } finally {
    delete globalThis.createImageBitmap;
  }
});

test("a cancelled decode stops taking work, including nested row patches", async () => {
  const blocks = [{ backgrounds: Array.from({ length: 40 }, () => ({ patch: { png: "AID/" } })) }];
  let count = 0, closed = 0;
  globalThis.createImageBitmap = async blob => {
    count++;
    assert.deepEqual([...new Uint8Array(await blob.arrayBuffer())], [0, 128, 255]);
    return { close: () => closed++ };
  };
  try {
    await decodePatches(blocks, () => count < 3, ["Station"]);
    assert.equal(closed, count, "cancelled in-flight bitmaps are never installed");
    releasePatches(blocks);
    assert.equal(count, 3);
    assert.equal(closed, count);
  } finally {
    delete globalThis.createImageBitmap;
  }
});

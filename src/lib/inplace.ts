/**
 * 原位翻译: each paragraph's translation painted over the original, in the colours around it,
 * the text shrunk until it fits where the original was. Shown as a layer over the image while
 * editing, and drawn into what is exported / copied (renderOutput) while it is on.
 */

import type { ImageItem } from "./images";

type Source = Pick<ImageItem, "id" | "strokes" | "rotation" | "crop">;

/** Each page owns its request. Pixel edits invalidate its translation even while streaming. */
export class TranslationJobs {
  private serial = 0;
  private active = new Map<string, Omit<Source, "id"> & { job: number }>();

  start({ id, strokes, rotation, crop }: Source) {
    const job = ++this.serial;
    this.active.set(id, { job, strokes, rotation, crop });
    return job;
  }
  current(id: string, job: number) {
    return this.active.get(id)?.job === job;
  }
  close(id: string) {
    this.active.delete(id);
  }
  prune(images: Source[]) {
    const removed: string[] = [];
    if (!this.active.size) return removed;
    const pages = new Map(images.map((p) => [p.id, p]));
    for (const [id, before] of this.active) {
      const p = pages.get(id);
      if (p && p.strokes === before.strokes && p.rotation === before.rotation && p.crop === before.crop) continue;
      removed.push(id);
      this.close(id);
    }
    return removed;
  }
}

/** One paragraph as the app read it, in output pixels (after rotation and crop). */
export interface Block {
  x: number;
  y: number;
  w: number;
  h: number;
  rows: number;
  rowH: number;
  text: string;
  bg: [number, number, number];
  fg: [number, number, number];
  /** The background isn't one flat colour: a frosted card instead of a solid one (only when
   * there is no erased patch). */
  busy: boolean;
  /** Its rows, [x, y, w, h] (none for vertical text): the translation goes row for row there. */
  lines?: [number, number, number, number][];
  /** The original was bold / centred: the translation is too. */
  bold?: boolean;
  align?: "left" | "center";
  /** Tight ink bounds on a uniform background, in output pixels. */
  paper?: { area: Pick<Block, "x" | "y" | "w" | "h">; underline: { y: number; h: number } | null }[];
  /** The picture there with the text taken out (PNG), drawn instead of a card. */
  patch?: { x: number; y: number; w: number; h: number; png: string } | null;
  /** The patch, decoded (for drawing into the exported picture). */
  bitmap?: ImageBitmap;
  /** Original row backgrounds for a paragraph joined across OCR tile boundaries. */
  backgrounds?: Block[];
}

/** Where and how a translation is drawn, in output pixels. */
export interface Fit {
  x: number;
  y: number;
  w: number;
  h: number;
  size: number;
  lineH: number;
  lines: string[];
  /** "rows": each line on one of the original's rows; "flow": evenly in the box. */
  mode: "rows" | "flow";
  /** Where each line starts and its middle (output pixels). */
  lineX: number[];
  lineY: number[];
}

export interface InPlace {
  /** Coordinate space of the cropped OCR input. The screen texture may be smaller. */
  width?: number;
  height?: number;
  status: "reading" | "translating" | "done" | "error";
  message?: string;
  blocks: Block[];
  translated: (string | null)[];
  fits: (Fit | null)[];
  target?: string;
  provider?: string;
  /** The language asked for ("zh", "en", "ja", "ko"): shown on the picker from the start. */
  lang?: string;
  /** The typeface the translations are laid out and drawn in. */
  font?: string;
}

export const FONT = `"Microsoft YaHei UI", "Microsoft YaHei", "Segoe UI", sans-serif`;

/** One typeface per translation, for the language it is in (a Chinese line mixing Segoe for its
 * Latin and YaHei for its characters looked uneven). Takes "简体中文" / "英语"… or "zh" / "en"…. */
export function fontFor(target?: string) {
  if (target === "英语" || target === "en") return `"Segoe UI Variable Text", "Segoe UI", "Microsoft YaHei UI", sans-serif`;
  if (target === "日语" || target === "ja") return `"Yu Gothic UI", "Meiryo UI", "Segoe UI", sans-serif`;
  if (target === "韩语" || target === "ko") return `"Malgun Gothic", "Segoe UI", sans-serif`;
  return FONT;
}

/** The typeface being measured with (set by fitAll). */
let measuring = FONT;

let measure: OffscreenCanvasRenderingContext2D | null = null;
const ctx = () => (measure ??= new OffscreenCanvas(1, 1).getContext("2d")!);

// CJK characters break anywhere; Latin words, digits and the like stay whole.
const CJK = "\\u2E80-\\u9FFF\\uAC00-\\uD7AF\\uF900-\\uFAFF\\uFF00-\\uFFEF";
const TOKENS = new RegExp(`[${CJK}]|[^\\s${CJK}]+|\\s+`, "g");
/** Punctuation that may not start a line (it stays at the end of the one before). */
const graphemes = new Intl.Segmenter(undefined, { granularity: "grapheme" });
const NO_START = "，。、！？；：）」』”’》〉…,.!?;:)]}%";

/** `text` in lines no wider than `maxW`; a word wider than a whole line is broken only with
 * `breakWords` (otherwise it overflows, and the caller sees that in the widths). */
function wrap(c: OffscreenCanvasRenderingContext2D, text: string, maxW: number, breakWords: boolean): string[] {
  const lines: string[] = [];
  let line = "";
  const width = (s: string) => c.measureText(s).width;
  for (const tok of text.match(TOKENS) ?? []) {
    if (/^\s+$/.test(tok)) {
      if (line) line += " ";
      continue;
    }
    if (!line.trim() || width(line + tok) <= maxW || NO_START.includes(tok[0])) {
      line += tok;
    } else {
      lines.push(line.trimEnd());
      line = tok;
    }
    if (breakWords && line.length > 1 && !line.includes(" ") && width(line) > maxW) {
      // Break long tokens at grapheme boundaries, never through an emoji.
      let piece = "";
      for (const { segment } of graphemes.segment(line)) {
        if (piece && width(piece + segment) > maxW) { lines.push(piece); piece = ""; }
        piece += segment;
      }
      line = piece;
    }
  }
  if (line.trim()) lines.push(line.trimEnd());
  return lines;
}

const LINE = 1.22;

const fontOf = (b: Block, size: number) => `${b.bold ? "bold " : ""}${size}px ${measuring}`;

/** Where each line goes at `size`: on the original's rows, or evenly in the box; left, or
 * centred as the original was. */
let wordBreaks: Intl.Segmenter | undefined;
/** Same row weighting and punctuation preferences as the native F1 renderer. */
function balanced(b: Block, text: string, size: number, c: OffscreenCanvasRenderingContext2D) {
  if (!b.lines || b.rows < 2 || b.rows > 8 || text.length > 2048 ||
      !(b.align === "center" || (b.paper?.length && b.paper.every(r => r.underline)))) return;
  const words = text.match(TOKENS) ?? [];
  if (words.length < 2 * b.rows || words.length > 512) return;
  const starts = new Set<number>();
  if (/[\u4e00-\u9fff]/u.test(text) && typeof Intl.Segmenter === "function") {
    wordBreaks ??= new Intl.Segmenter("zh", { granularity: "word" });
    for (const word of wordBreaks.segment(text)) starts.add(word.index);
  }
  let offset = 0;
  const offsets = words.map(word => offset += word.length);
  let rest = b.lines.reduce((sum, r) => sum + r[2], 0);
  const result: string[] = [];
  let start = 0;
  for (const [i, row] of b.lines.entries()) {
    const remaining = words.slice(start).join("").trim();
    const total = c.measureText(remaining).width;
    if (total > rest + 1) return;
    if (i + 1 === b.rows) {
      if (!remaining || total > row[2] + 0.5) return;
      return [...result, remaining];
    }
    const target = total * row[2] / rest;
    let prefix = "", best = Infinity, split = -1;
    for (let j = start; j <= words.length - (b.rows - i); j++) {
      prefix += words[j];
      const next = words[j + 1][0], line = prefix.trim();
      if (!line || !next.trim() || NO_START.includes(next) || /[（“‘《「【(]$/.test(line)) continue;
      const advance = c.measureText(line).width;
      if (advance > row[2] + 0.5) break;
      if (advance < target * 0.55 || total - advance > rest - row[2] + size * 0.4) continue;
      const bonus = /[，。、！？：；,;:!?]$/.test(line) ? 2.75 : starts.has(offsets[j]) ? 1.25 : 0;
      const score = Math.abs(advance - target) - size * bonus;
      if (score < best) { best = score; split = j + 1; }
      if (advance > target + size * 3) break;
    }
    if (split < 0) return;
    result.push(words.slice(start, split).join("").trim());
    start = split;
    rest -= row[2];
  }
}

function place(b: Block, f: Omit<Fit, "lineX" | "lineY">): Fit {
  const c = ctx();
  c.font = fontOf(b, f.size);
  const widths = f.lines.map((l) => c.measureText(l).width);
  const centre = b.align === "center";
  if (f.mode === "rows" && b.lines) {
    const rows = b.lines;
    return {
      ...f,
      lineX: f.lines.map((_, k) => (centre ? b.x + (b.w - widths[k]) / 2 : rows[k][0])),
      lineY: f.lines.map((_, k) => {
        const row = b.paper?.[k], u = row?.underline;
        if (u) return u.y - Math.max(1, u.h * 0.55) - f.size / 2;
        return row && !(centre && b.rows === 1) ? row.area.y + row.area.h / 2 : rows[k][1] + rows[k][3] / 2;
      }),
    };
  }
  const pad = Math.max(2, b.rowH * 0.3);
  const top = (f.h - f.lines.length * f.lineH) / 2;
  return {
    ...f,
    lineX: f.lines.map((_, k) => (centre ? f.x + (f.w - widths[k]) / 2 : f.x + pad)),
    lineY: f.lines.map((_, k) => f.y + top + (k + 0.5) * f.lineH),
  };
}

/**
 * Where and how big `text` goes in the paragraph's place. First row for row: the original's
 * rows keep their places (indent, spacing), each taking one line of the translation, as large
 * as the original text where it fits. Otherwise evenly in the box: the largest size at which it
 * fits without breaking words; a one-row label that still doesn't fit grows to the right, up to
 * `right` (the next text on that row, or a little past its own end); a paragraph grows downwards.
 */
export function fitBlock(b: Block, raw: string, right = Infinity): Fit {
  const text = raw.trim();
  const c = ctx();
  const padX = Math.max(2, b.rowH * 0.3);
  const padY = Math.max(1, b.rowH * 0.1);
  const box = { x: b.x - padX, y: b.y - padY, w: b.w + 2 * padX, h: b.h + 2 * padY };
  const room = Math.max(b.w, right - b.x - padX);
  const widest = (lines: string[]) => Math.max(0, ...lines.map((l) => c.measureText(l).width));
  let max = Math.max(6, Math.min(b.rowH * 0.8, box.h / LINE));
  for (const [i, row] of (b.lines ?? []).entries()) {
    const prior = b.lines![i - 1];
    if (!prior) continue;
    const step = row[1] + row[3] / 2 - prior[1] - prior[3] / 2;
    if (step > 0) max = Math.min(max, Math.max(6, step / LINE));
  }
  for (const { area, underline } of b.paper ?? []) {
    max = Math.min(max, Math.max(6, underline ? (underline.y - area.y) * 0.92 : area.h * 1.1));
  }
  const min = Math.max(6, max * 0.68);
  const rows = b.lines && b.lines.length === b.rows ? b.lines : null;
  if (rows) {
    // Left-aligned rows may not run past the paragraph's right edge; centred ones use its width.
    const maxW = b.align === "center" ? b.w : Math.min(...rows.map((r) => b.x + b.w - r[0])) + b.rowH * 0.15;
    for (let size = Math.min(max, b.rowH * 0.8); size >= min; size *= 0.94) {
      c.font = fontOf(b, size);
      const lines = balanced(b, text, size, c) ?? wrap(c, text, maxW, false);
      if (lines.length <= rows.length && widest(lines) <= maxW + 0.5) return place(b, { ...box, size, lineH: size * LINE, lines, mode: "rows" });
    }
  }
  let size = max;
  let lines: string[] = [];
  for (;;) {
    c.font = fontOf(b, size);
    lines = wrap(c, text, b.w, false);
    if (lines.length * size * LINE <= box.h + 0.5 && widest(lines) <= b.w + 0.5) break;
    if (size <= min) {
      // One row that is longer translated: first on one line, using the room to its right (as
      // large as fits there), so it doesn't spill onto the row below.
      if (b.rows === 1) {
        let one = 0;
        for (let s = Math.min(max, b.rowH * 0.7); s >= min; s *= 0.95) {
          c.font = fontOf(b, s);
          if (c.measureText(text).width <= room) {
            one = s;
            break;
          }
        }
        if (one) {
          size = one;
          lines = [text];
          box.w = Math.max(box.w, c.measureText(text).width + 2 * padX);
          break;
        }
      }
      const sentence = b.rows === 1 && b.w > b.rowH * 6 ? twoLines(c, b, text) : null;
      if (sentence) {
        ({ size, lines } = sentence);
        // Centred on the row: a little above and below it, as a chat bubble has room for.
        const h = lines.length * size * LINE + padY;
        if (h > box.h) {
          box.y -= (h - box.h) / 2;
          box.h = h;
        }
      } else if (b.rows === 1) {
        // One line, as large as fits the room to the right.
        size = Math.max(min, Math.min(max, b.rowH * 0.7));
        c.font = fontOf(b, size);
        const need = c.measureText(text).width;
        if (need > room) size = Math.max(6, (size * room) / need);
        c.font = fontOf(b, size);
        lines = [text];
        box.w = Math.max(box.w, Math.min(room, c.measureText(text).width) + 2 * padX);
      } else {
        // Wider than the column only for a word that doesn't fit it at all.
        const word = widest(text.match(TOKENS) ?? []);
        const inner = Math.min(room, Math.max(b.w, word));
        lines = wrap(c, text, inner, true);
        box.w = Math.max(box.w, inner + 2 * padX);
      }
      break;
    }
    size = Math.max(min, size * 0.94);
  }
  const lineH = size * LINE;
  const h = Math.max(box.h, lines.length * lineH + padY);
  return place(b, { ...box, h, size, lineH, lines, mode: "flow" });
}

/** A one-row sentence that is longer translated: smaller, on up to two lines within its width
 * and 1.7 times its height; null when even that doesn't fit. */
function twoLines(c: OffscreenCanvasRenderingContext2D, b: Block, text: string) {
  for (let size = b.rowH * 0.62; size >= Math.max(7, b.rowH * 0.42); size *= 0.95) {
    c.font = fontOf(b, size);
    const lines = wrap(c, text, b.w, false);
    const wide = Math.max(...lines.map((l) => c.measureText(l).width));
    if (lines.length <= 2 && wide <= b.w + 0.5 && lines.length * size * LINE <= b.h * 1.7) return { size, lines };
  }
  return null;
}

/** How far right paragraph `i` may grow: to the next text beside it, a little past its own end,
 * and never past the picture. */
function rightLimits(blocks: Block[], width: number) {
  const rights = blocks.map(b => Math.min(width, b.x + b.w + Math.max(b.w * 0.6, b.rowH * 4)));
  // Compare each pair once while their vertical spans overlap.
  const order = blocks.map((_, i) => i).sort((a, b) => blocks[a].y - blocks[b].y);
  const active: number[] = [];
  for (const i of order) {
    const b = blocks[i];
    let count = 0;
    for (const j of active) {
      const o = blocks[j];
      if (o.y + o.h <= b.y) continue;
      active[count++] = j;
      if (Math.min(b.h, o.y + o.h - b.y) <= 0.3 * Math.min(b.h, o.h)) continue;
      if (o.x >= b.x + b.w * 0.5) rights[i] = Math.min(rights[i], o.x - b.rowH * 0.4);
      if (b.x >= o.x + o.w * 0.5) rights[j] = Math.min(rights[j], b.x - o.rowH * 0.4);
    }
    active.length = count;
    active.push(i);
  }
  return rights;
}

/** Fits for the translations, reusing the earlier fit of a translation that hasn't changed; then
 * text that was the same size in the picture is the same size translated (the smallest of them). */
const rightsCache = new WeakMap<Block[], { width: number; values: number[] }>();
export function fitAll(blocks: Block[], translated: (string | null)[], before?: InPlace, width = Infinity, font = FONT, streaming = false): (Fit | null)[] {
  measuring = font;
  const cached = rightsCache.get(blocks);
  const rights = cached?.width === width ? cached.values : rightLimits(blocks, width);
  if (cached?.values !== rights) rightsCache.set(blocks, { width, values: rights });
  const fits = blocks.map((b, i) => {
    const t = translated[i];
    if (!t) return null;
    if (before?.status === "translating" && before.width === width && before.translated[i] === t && before.blocks === blocks && before.fits[i] && before.font === font) return before.fits[i];
    return fitBlock(b, t, rights[i]);
  });
  // Reusing previously harmonised sizes makes the final result depend on
  // network chunk boundaries. Keep the measured sizes until completion.
  return streaming ? fits : evenSizes(blocks, fits, rights);
}

// Each weight has a moving window of similar row heights. A count tree
// over the sorted font sizes gives the same upper median in O(log n).
function medianSizes(blocks: Block[], fits: (Fit | null)[]) {
  const result = new Float64Array(fits.length);
  for (const bold of [false, true]) {
    const ids = blocks.map((_, i) => i).filter(i => fits[i] && !!blocks[i].bold === bold);
    if (!ids.length) continue;
    const bySize = ids.slice().sort((i, j) => fits[i]!.size - fits[j]!.size);
    const base = 2 ** Math.ceil(Math.log2(ids.length));
    const counts = new Int32Array(base * 2), rank = new Int32Array(fits.length);
    bySize.forEach((i, k) => { rank[i] = base + k; });
    const change = (i: number, delta: number) => {
      for (let j = rank[i]; j; j >>= 1) counts[j] += delta;
    };
    ids.sort((i, j) => blocks[i].rowH - blocks[j].rowH);
    let start = 0, end = 0;
    for (const i of ids) {
      const h = blocks[i].rowH;
      while (end < ids.length) {
        const z = blocks[ids[end]].rowH;
        if (z - h > 0.15 * z) break;
        change(ids[end++], 1);
      }
      while (start < end && h - blocks[ids[start]].rowH > 0.15 * h) change(ids[start++], -1);
      let node = 1, middle = (end - start) >> 1;
      while (node < base) {
        node *= 2;
        if (middle >= counts[node]) { middle -= counts[node]; node++; }
      }
      result[i] = fits[bySize[node - base]]!.size;
    }
  }
  return result;
}

/** One size for text that looked alike: among blocks of the same weight whose rows are within
 * 15 % in height (a bold heading and the text under it stay apart), each
 * takes their (upper) median size — smaller where it was larger (everything still fits), larger where it
 * was smaller only for lines on the original rows that still fit there (a row without ascenders
 * or descenders, "1 star", reads a little short). */
function evenSizes(blocks: Block[], fits: (Fit | null)[], rights: number[]): (Fit | null)[] {
  const c = ctx(), sizes = medianSizes(blocks, fits);
  return fits.map((f, i) => {
    if (!f) return f;
    const b = blocks[i];
    if (b.rows > 1 || b.paper?.some(r => r.underline)) return f;
    const median = sizes[i];
    if (median < f.size - 0.25) return place(b, { ...f, size: median, lineH: median * LINE });
    if (median > f.size + 0.25 && f.mode === "rows" && b.lines) {
      c.font = fontOf(b, median);
      const limit = b.align === "center" ? b.x + b.w : Math.max(b.x + b.w, rights[i]);
      const fitsThere = f.lines.every((l, k) => (b.align === "center" ? c.measureText(l).width <= b.w : f.lineX[k] + c.measureText(l).width <= limit));
      // A one-row item may grow more (a short word's box is tight); a paragraph's rows stay within theirs.
      if (fitsThere && median <= b.rowH * (b.rows === 1 ? 1.3 : 1.05)) return place(b, { ...f, size: median, lineH: median * LINE });
    }
    return f;
  });
}

const rgb = (c: [number, number, number], a = 1) => (a === 1 ? `rgb(${c[0]},${c[1]},${c[2]})` : `rgba(${c[0]},${c[1]},${c[2]},${a})`);
export const css = rgb;

/** The translations on, per image (by item id), for renderOutput. */
const live = new Map<string, InPlace>();
export function setLive(all: Record<string, InPlace>) {
  for (const [id, v] of live) {
    if (all[id]?.blocks !== v.blocks) releasePatches(v.blocks);
  }
  live.clear();
  for (const [id, v] of Object.entries(all)) live.set(id, v);
}

export function releasePatches(blocks: Block[]) {
  for (const block of blocks) {
    if (block.backgrounds) releasePatches(block.backgrounds);
    block.bitmap?.close();
    delete block.bitmap;
  }
}

export function requireTranslation(id: string, expected: InPlace | undefined) {
  if (live.get(id) !== expected) throw new Error("译文已变化，请重新导出");
  if (expected && expected.status !== "done") throw new Error("翻译未完成，请稍候或关闭译文");
}

export function backgrounds(b: Block, f: Fit): { b: Block; f: Pick<Fit, "x" | "y" | "w" | "h"> }[] {
  if (b.backgrounds) return b.backgrounds.flatMap(row => row.paper?.length
    ? row.paper.map(r => ({ b: row, f: r.area })) : [{ b: row, f: row }]);
  return b.paper?.length ? b.paper.map(r => ({ b, f: r.area })) : [{ b, f }];
}

/** Paints the image's translations onto its exported picture (output pixels, no transform). */
export function bakeInPlace(out: OffscreenCanvas, itemId: string) {
  const v = live.get(itemId);
  if (!v) return;
  if (v.status !== "done") throw new Error("翻译未完成，请稍候或关闭译文");
  paintInPlace(out, v);
}

/** Decodes the erased patches of `blocks` (for drawing into exported pictures). */
function decodePng(base64: string) {
  const native = (Uint8Array as typeof Uint8Array & { fromBase64?(s: string): Uint8Array<ArrayBuffer> }).fromBase64;
  if (native) return native(base64);
  const text = atob(base64);
  const bytes = new Uint8Array(text.length);
  for (let i = 0; i < text.length; i++) bytes[i] = text.charCodeAt(i);
  return bytes;
}

export async function decodePatches(blocks: Block[], active: () => boolean, translated: (string | null)[]) {
  // Untranslated rows retain the original pixels in both preview and export.
  const sources: Block[] = [];
  for (const [i, block] of blocks.entries()) {
    if (!translated[i]) continue;
    for (const b of block.backgrounds ?? [block]) {
      if (b.patch && !b.bitmap) sources.push(b);
    }
  }
  let next = 0;
  const decode = async () => {
    while (next < sources.length && active()) {
      const b = sources[next++];
      try {
        const bytes = decodePng(b.patch!.png);
        const bitmap = await createImageBitmap(new Blob([bytes], { type: "image/png" }));
        if (!active()) return bitmap.close();
        b.bitmap = bitmap;
      } catch {
        /* drawn with a card instead */
      }
    }
  };
  await Promise.all(Array.from({ length: Math.min(6, sources.length) }, decode));
}

/** All the backgrounds first (the picture with the text erased, or a card), then all the text,
 * so a background never hides a neighbour's words. */
export function paintInPlace(out: OffscreenCanvas, v: InPlace) {
  const g = out.getContext("2d")!;
  const items = v.fits.flatMap((f, i) => (f ? [{ f, b: v.blocks[i] }] : []));
  if (!items.length) return;
  g.save();
  const scaleX = out.width / (v.width || out.width), scaleY = out.height / (v.height || out.height);
  g.setTransform(scaleX, 0, 0, scaleY, 0, 0);
  // Snapshot only the areas that need a frosted fallback, never a second whole page.
  const layers = items.flatMap(({ b, f }) => backgrounds(b, f));
  const originals = layers.map(({ b, f }) => {
    if (!b.busy || b.bitmap) return null;
    const pad = b.rowH * 1.2;
    const x = Math.max(0, Math.floor((f.x - pad) * scaleX));
    const y = Math.max(0, Math.floor((f.y - pad) * scaleY));
    const w = Math.min(out.width - x, Math.ceil((f.w + 2 * pad) * scaleX));
    const h = Math.min(out.height - y, Math.ceil((f.h + 2 * pad) * scaleY));
    if (w <= 0 || h <= 0) return null;
    const region = new OffscreenCanvas(w, h);
    region.getContext("2d")!.drawImage(out, x, y, w, h, 0, 0, w, h);
    return { region, x, y, w, h };
  });
  for (const [index, { f, b }] of layers.entries()) {
    const original = originals[index];
    if (b.bitmap && b.patch) {
      g.drawImage(b.bitmap, b.patch.x, b.patch.y);
      continue;
    }
    if (b.paper?.length) {
      g.fillStyle = rgb(b.bg);
      g.fillRect(f.x, f.y, f.w, f.h);
      continue;
    }
    g.save();
    g.beginPath();
    g.roundRect(f.x, f.y, f.w, f.h, b.busy ? Math.min(f.h / 2, b.rowH * 0.18) : 2);
    g.clip();
    if (b.busy && original) {
      g.filter = `blur(${Math.max(2, b.rowH * scaleY * 0.35)}px)`;
      const { region, x, y, w, h } = original;
      g.drawImage(region, x / scaleX, y / scaleY, w / scaleX, h / scaleY);
      region.width = 0;
      g.filter = "none";
      g.fillStyle = rgb(b.bg, 0.72);
    } else {
      g.fillStyle = rgb(b.bg);
    }
    g.fillRect(f.x, f.y, f.w, f.h);
    g.restore();
  }
  g.textBaseline = "middle";
  for (const { f, b } of items) {
    g.fillStyle = rgb(b.fg);
    g.font = `${b.bold ? "bold " : ""}${f.size}px ${v.font ?? FONT}`;
    f.lines.forEach((line, k) => {
      g.fillText(line, f.lineX[k], f.lineY[k]);
      const rule = f.mode === "rows" && b.paper?.[k]?.underline;
      if (rule) g.fillRect(f.lineX[k], rule.y, g.measureText(line).width, rule.h);
    });
  }
  g.restore();
}

/** The translation as text, paragraphs in reading order (for 复制译文). */
export function translatedText(v: InPlace) {
  return v.translated.map((t, i) => t ?? v.blocks[i]?.text ?? "").filter(Boolean).join("\n");
}

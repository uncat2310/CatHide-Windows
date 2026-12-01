/**
 * 原位翻译: each paragraph's translation painted over the original, in the colours around it,
 * the text shrunk until it fits where the original was. Shown as a layer over the image while
 * editing, and drawn into what is exported / copied (renderOutput) while it is on.
 */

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
  /** The background isn't one flat colour: a frosted card instead of a solid one. */
  busy: boolean;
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
  /** From the box's top to the first line (the text is centred vertically). */
  top: number;
}

export interface InPlace {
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
    while (breakWords && width(line) > maxW && line.length > 1 && !line.includes(" ")) {
      let n = line.length - 1;
      while (n > 1 && width(line.slice(0, n)) > maxW) n--;
      lines.push(line.slice(0, n));
      line = line.slice(n);
    }
  }
  if (line.trim()) lines.push(line.trimEnd());
  return lines;
}

const LINE = 1.22;

/**
 * Where and how big `text` goes in the paragraph's place: the largest size, up to the original
 * text's, at which it fits without breaking words. A one-row label that still doesn't fit (a
 * two-character name becoming "Xiao Ju") grows to the right instead, up to `right` (the next
 * text on that row, or a little past its own end); a paragraph grows downwards.
 */
export function fitBlock(b: Block, text: string, right = Infinity): Fit {
  const c = ctx();
  const padX = Math.max(2, b.rowH * 0.3);
  const padY = Math.max(1, b.rowH * 0.1);
  const box = { x: b.x - padX, y: b.y - padY, w: b.w + 2 * padX, h: b.h + 2 * padY };
  const room = Math.max(b.w, right - b.x - padX);
  const widest = (lines: string[]) => Math.max(0, ...lines.map((l) => c.measureText(l).width));
  const max = Math.max(6, Math.min(b.rowH * 0.8, box.h / LINE));
  const min = Math.max(7, b.rowH * 0.55);
  let size = max;
  let lines: string[] = [];
  for (;;) {
    c.font = `${size}px ${measuring}`;
    lines = wrap(c, text, b.w, false);
    if (lines.length * size * LINE <= box.h + 0.5 && widest(lines) <= b.w + 0.5) break;
    if (size <= min) {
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
        c.font = `${size}px ${measuring}`;
        const need = c.measureText(text).width;
        if (need > room) size = Math.max(6, (size * room) / need);
        c.font = `${size}px ${measuring}`;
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
  return { ...box, h, size, lineH, lines, top: (h - lines.length * lineH) / 2 };
}

/** A one-row sentence that is longer translated: smaller, on up to two lines within its width
 * and 1.7 times its height; null when even that doesn't fit. */
function twoLines(c: OffscreenCanvasRenderingContext2D, b: Block, text: string) {
  for (let size = b.rowH * 0.62; size >= Math.max(7, b.rowH * 0.42); size *= 0.95) {
    c.font = `${size}px ${measuring}`;
    const lines = wrap(c, text, b.w, false);
    const wide = Math.max(...lines.map((l) => c.measureText(l).width));
    if (lines.length <= 2 && wide <= b.w + 0.5 && lines.length * size * LINE <= b.h * 1.7) return { size, lines };
  }
  return null;
}

/** How far right paragraph `i` may grow: to the next text beside it, a little past its own end,
 * and never past the picture. */
function rightOf(blocks: Block[], i: number, width: number) {
  const b = blocks[i];
  let right = Math.min(width, b.x + b.w + Math.max(b.w * 0.6, b.rowH * 4));
  for (const [j, o] of blocks.entries()) {
    if (j === i || o.x < b.x + b.w * 0.5) continue;
    const overlap = Math.min(b.y + b.h, o.y + o.h) - Math.max(b.y, o.y);
    if (overlap > 0.3 * Math.min(b.h, o.h)) right = Math.min(right, o.x - b.rowH * 0.4);
  }
  return right;
}

/** Fits for the translations, reusing the earlier fit of a translation that hasn't changed; then
 * text that was the same size in the picture is the same size translated (the smallest of them). */
export function fitAll(blocks: Block[], translated: (string | null)[], before?: InPlace, width = Infinity, font = FONT): (Fit | null)[] {
  measuring = font;
  const fits = blocks.map((b, i) => {
    const t = translated[i];
    if (!t) return null;
    if (before && before.translated[i] === t && before.blocks === blocks && before.fits[i] && before.font === font) return before.fits[i];
    return fitBlock(b, t, rightOf(blocks, i, width));
  });
  return evenSizes(blocks, fits);
}

/** One size for text that looked alike: among blocks whose rows are within 12 % in height, none
 * is larger than their median size (only ever smaller, so everything still fits; one long
 * sentence squeezed small doesn't drag the rest down with it). */
function evenSizes(blocks: Block[], fits: (Fit | null)[]): (Fit | null)[] {
  return fits.map((f, i) => {
    if (!f) return f;
    const h = blocks[i].rowH;
    const group: number[] = [];
    fits.forEach((o, j) => {
      if (o && Math.abs(blocks[j].rowH - h) <= 0.12 * Math.max(h, blocks[j].rowH)) group.push(o.size);
    });
    group.sort((a, b) => a - b);
    const cap = Math.min(f.size, group[Math.floor((group.length - 1) / 2)] ?? f.size);
    if (cap >= f.size - 0.25) return f;
    const lineH = cap * LINE;
    return { ...f, size: cap, lineH, top: (f.h - f.lines.length * lineH) / 2 };
  });
}

const rgb = (c: [number, number, number], a = 1) => (a === 1 ? `rgb(${c[0]},${c[1]},${c[2]})` : `rgba(${c[0]},${c[1]},${c[2]},${a})`);
export const css = rgb;

/** The translations on, per image (by item id), for renderOutput. */
const live = new Map<string, InPlace>();
export function setLive(all: Record<string, InPlace>) {
  live.clear();
  for (const [id, v] of Object.entries(all)) if (v.fits.some(Boolean)) live.set(id, v);
}

/** Paints the image's translations onto its exported picture (output pixels, no transform). */
export function bakeInPlace(out: OffscreenCanvas, itemId: string) {
  const v = live.get(itemId);
  if (v) paintInPlace(out, v);
}

/** All the cards first, then all the text, so a card never hides its neighbour's words. */
export function paintInPlace(out: OffscreenCanvas, v: InPlace) {
  const g = out.getContext("2d")!;
  const items = v.fits.flatMap((f, i) => (f ? [{ f, b: v.blocks[i] }] : []));
  if (!items.length) return;
  g.save();
  g.setTransform(1, 0, 0, 1, 0, 0);
  // Frosted cards blur the picture as it was, not their neighbours' cards.
  let original: OffscreenCanvas | null = null;
  if (items.some((t) => t.b.busy)) {
    original = new OffscreenCanvas(out.width, out.height);
    original.getContext("2d")!.drawImage(out, 0, 0);
  }
  for (const { f, b } of items) {
    g.save();
    g.beginPath();
    g.roundRect(f.x, f.y, f.w, f.h, b.busy ? Math.min(f.h / 2, b.rowH * 0.18) : 2);
    g.clip();
    if (b.busy && original) {
      g.filter = `blur(${Math.max(2, b.rowH * 0.35)}px)`;
      g.drawImage(original, 0, 0);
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
    g.font = `${f.size}px ${v.font ?? FONT}`;
    const pad = Math.max(2, b.rowH * 0.3);
    f.lines.forEach((line, k) => g.fillText(line, f.x + pad, f.y + f.top + (k + 0.5) * f.lineH));
  }
  g.restore();
}

/** The translation as text, paragraphs in reading order (for 复制译文). */
export function translatedText(v: InPlace) {
  return v.translated.map((t, i) => t ?? v.blocks[i]?.text ?? "").filter(Boolean).join("\n");
}

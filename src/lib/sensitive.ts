import { invoke } from "@tauri-apps/api/core";
import type { MaskCompositor } from "../engine/mask";
import type { ImageItem } from "./images";
import type { Effect, Granularity } from "./model";
import { inTauri } from "./platform";
import type { Stroke } from "./strokes";

// 自动识别: OCR words and QR codes / barcodes come from Windows (detect.rs, all on this computer);
// the rules below decide which of them are sensitive. Results are suggestions the user confirms.

export type Kind = "phone" | "email" | "id" | "card" | "address" | "name" | "number" | "code";

export const KIND_TITLE: Record<Kind, string> = {
  phone: "电话",
  email: "邮箱",
  id: "证件号",
  card: "银行卡",
  address: "地址",
  name: "姓名",
  number: "编号",
  code: "二维码",
};
export const KIND_ORDER: Kind[] = ["phone", "address", "name", "email", "id", "card", "number", "code"];

interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface Suggestion {
  id: number;
  kind: Kind;
  /** What was read there (shown as the box's tooltip); empty for codes. */
  text: string;
  /** Texture pixels of the unrotated image. */
  rect: Rect;
}

interface Detection {
  lines: { words: { text: string; rect: Rect }[] }[];
  codes: { kind: "qr" | "barcode"; rect: Rect }[];
  language: string | null;
}

declare global {
  interface Window {
    /** Dev builds in a browser: stand-in for the Windows OCR command. */
    __cathideDetect?: (w: number, h: number) => Promise<Detection>;
  }
}

export const canDetect = inTauri || (import.meta.env.DEV && typeof window !== "undefined");

/** Read the image (unmasked, at texture size) and return what looks sensitive. */
export async function findSensitive(c: MaskCompositor, item: ImageItem & { tex: WebGLTexture }): Promise<Suggestion[]> {
  const w = item.texWidth;
  const h = item.texHeight;
  let found: Detection;
  if (inTauri) {
    const px = c.renderFull(item, []);
    found = await invoke<Detection>("detect_image", px, { headers: { "x-width": String(w), "x-height": String(h) } });
    if (!found.language && !found.codes.length) throw new Error("这台电脑没有可用的文字识别语言，请在 Windows 设置 → 时间和语言 → 语言中添加中文或英文");
  } else if (window.__cathideDetect) found = await window.__cathideDetect(w, h);
  else throw new Error("自动识别需要在 Windows 版中使用");
  return dedupe([...found.lines.flatMap(matchLine), ...found.codes.map((k) => ({ kind: "code" as const, text: k.kind === "qr" ? "二维码" : "条形码", rect: k.rect }))]);
}

/** Rectangle stroke covering a suggestion, with a little margin, in original pixels. */
export function suggestionStroke(s: Suggestion, item: ImageItem, effect: Effect, granularity: Granularity, group: number): Stroke {
  const k = item.width / item.texWidth;
  const pad = s.kind === "code" ? 2 : Math.max(2, s.rect.h * 0.18);
  const x0 = Math.max(0, (s.rect.x - pad) * k);
  const y0 = Math.max(0, (s.rect.y - pad) * k);
  const x1 = Math.min(item.width, (s.rect.x + s.rect.w + pad) * k);
  const y1 = Math.min(item.height, (s.rect.y + s.rect.h + pad) * k);
  return { tool: "rectangle", diameter: 0, points: [], rect: { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }, effect, granularity, group };
}

// ---------------------------------------------------------------------------------------------
// Rules

interface Rule {
  kind: Kind;
  re: RegExp;
  /** Index of the capture group to cover (default: the whole match). */
  group?: number;
  /** Final say on a match (checksums, trimming); return null to drop it. */
  check?: (text: string) => string | null;
}

const CJK = "\\u3400-\\u9fff";
const isAsciiWord = (ch: string | undefined) => !!ch && /[A-Za-z0-9@.+#-]/.test(ch);
const digits = (s: string) => s.replace(/\D/g, "");

function luhn(num: string) {
  let sum = 0;
  for (let i = 0; i < num.length; i++) {
    let d = +num[num.length - 1 - i];
    if (i % 2) d = d * 2 > 9 ? d * 2 - 9 : d * 2;
    sum += d;
  }
  return sum % 10 === 0;
}

const NAME_STOP = /(电话|手机|联系|地址|号码|微信|邮箱|身份).*$/;
/** Words before the address itself: "我的地址是", "寄到", "住在". */
const ADDRESS_LEAD = /^.*?(?:(?:地址|住址)(?:是|为|在)?[:：]?|(?:寄|送|发|邮)(?:到|往|至)|住在)|^(?:到|往|至|在)/;

// Order matters: earlier rules claim their characters first.
const RULES: Rule[] = [
  { kind: "email", re: /[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}/g },
  // China resident ID (18 digits with a date of birth inside).
  { kind: "id", re: /(?<!\d)\d{6}(?:19|20)\d{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])\d{3}[\dXx](?!\d)/g },
  // Singapore NRIC / FIN.
  { kind: "id", re: /(?<![A-Za-z0-9])[STFGM]\d{7}[A-Z](?![A-Za-z0-9])/gi },
  { kind: "card", re: /(?<!\d)\d(?:[ -]?\d){12,18}(?!\d)/g, check: (t) => (luhn(digits(t)) ? t : null) },
  // Phone numbers, but not a piece of a longer spaced-out number ("6222 0212 3456…").
  { kind: "phone", re: /(?<![\d+][ -]?)(?:\+?86[ -]?)?1[3-9]\d(?:[ -]?\d){8}(?![ -]?\d)/g },
  { kind: "phone", re: /(?<![\d+][ -]?)(?:\+?65[ -]?)?[3689]\d{3}[ -]?\d{4}(?![ -]?\d)/g },
  { kind: "phone", re: /\+\d{1,3}[ -]?\d(?:[ -]?\d){6,13}(?!\d)/g },
  { kind: "phone", re: /(?<!\d)0\d{2,3}-\d{7,8}(?!\d)/g },
  // After a label: 收件人 张三 / Name: Tan Ah Kow. Words that also appear in running text
  // (甲方, 房东…) count only when a colon follows (OCR sometimes reads it as 。).
  ...[
    "(?:收件人|收货人|寄件人|联系人|姓名|户名|开户名|持卡人|Name|Recipient)[)）]?\\s*[:：。]?",
    "(?:出租人|承租人|房东|租客|业主|甲方|乙方|客户|申请人|借款人|担保人|Tenant|Landlord)[)）]?\\s*[:：。]",
  ].map(
    (label): Rule => ({
      kind: "name",
      re: new RegExp(`${label}\\s*([${CJK}·]{2,8}|[A-Z][A-Za-z'.-]+(?: [A-Z][A-Za-z'.-]+){0,3})`, "g"),
      group: 1,
      check: (t) => {
        const v = t.replace(NAME_STOP, "");
        return v.length >= 2 ? v.slice(0, /[A-Za-z]/.test(v) ? undefined : 4) : null;
      },
    }),
  ),
  // A short Chinese name right before a mobile number, as on parcel labels: 林小满 13912345678.
  { kind: "name", re: new RegExp(`(?<![${CJK}])([${CJK}]{2,3})\\s*(?=(?:\\+?86)?1[3-9]\\d{9}(?!\\d))`, "g"), group: 1, check: (t) => t.replace(NAME_STOP, "") || null },
  // Chinese addresses: …省/市/区/县 … 路/街/号/幢/室…
  {
    kind: "address",
    re: new RegExp(
      `[${CJK}]{2,}(?:省|自治区|市|区|县|镇)[${CJK}A-Za-z0-9 #\\-—()（）]*?(?:路|街|道|巷|弄|村|号|栋|幢|楼|室|单元|大厦|小区|花园|广场|公寓)[${CJK}A-Za-z0-9#\\-—()（）]*`,
      "g",
    ),
    check: (t) => t.replace(ADDRESS_LEAD, "") || null,
  },
  // Singapore: Blk 123 …, 12 Orchard Road, #12-34, Singapore 123456.
  { kind: "address", re: /\b(?:Blk|Block)\s*\d+[A-Z]?\b.*$/gi },
  {
    kind: "address",
    re: /\b\d{1,4}[A-Z]?\s+(?:[A-Z][a-z]+\s+){1,4}(?:Road|Rd|Street|St|Avenue|Ave|Drive|Dr|Crescent|Cres|Lane|Ln|Way|Walk|Close|Place|Pl|Link|Central|Rise|View|Park|Boulevard)\b.*$/g,
  },
  { kind: "address", re: /#\d{1,3}-\d{1,5}[A-Z]?/g },
  { kind: "address", re: /\b(?:Singapore|S)\s?\(?\d{6}\)?(?!\d)/g },
  // After a label: 地址：… (rest of the line).
  { kind: "address", re: /(?:收货地址|收件地址|寄件地址|详细地址|地址|住址|Address)\s*[:：]\s*(.{4,})$/gi, group: 1 },
  // Order / tracking / account numbers.
  {
    kind: "number",
    re: /(?:订单号|订单编号|单号|运单号|快递单号|账号|帐号|会员号|卡号|Order(?: No\.?)?|Tracking(?: No\.?)?|Account)\s*[:：#]?\s*([A-Za-z0-9][A-Za-z0-9 -]{3,}[A-Za-z0-9])/gi,
    group: 1,
  },
  {
    kind: "number",
    re: /(?<![A-Za-z0-9])[A-Za-z]{0,4}\d(?:[ -]?\d){9,}[A-Za-z]{0,2}(?![A-Za-z0-9])/g,
    check: (t) => (/^(?:19|20)\d{2}[-/.]\d{1,2}[-/.]\d{1,2}/.test(t) ? null : t),
  },
];

interface Glyph {
  rect: Rect;
}

/** One OCR line → its text, with a box for every character (spaces only between Latin words). */
function lineText(words: Detection["lines"][number]["words"]) {
  let text = "";
  const glyphs: (Glyph | null)[] = [];
  words.forEach((w, i) => {
    const chars = Array.from(w.text);
    // A space only where the page shows one: Windows OCR also splits inside words and numbers
    // ("1 39 1234 5678", "demo1 1@example.com", "+ 65"). Digits always stay together.
    const prev = text[text.length - 1];
    const before = words[i - 1];
    const gap = before ? w.rect.x - (before.rect.x + before.rect.w) : 0;
    const spaced = before && gap > 0.22 * Math.max(w.rect.h, before.rect.h);
    if (i > 0 && isAsciiWord(prev) && isAsciiWord(chars[0]) && spaced && !(/\d/.test(prev) && /\d/.test(chars[0]))) {
      text += " ";
      glyphs.push(null);
    }
    // Windows OCR boxes whole words; split them evenly between the characters.
    chars.forEach((ch, j) => {
      text += ch;
      for (let u = 1; u < ch.length; u++) glyphs.push(null); // surrogate pairs take two slots
      glyphs.push({ rect: { x: w.rect.x + (w.rect.w * j) / chars.length, y: w.rect.y, w: w.rect.w / chars.length, h: w.rect.h } });
    });
  });
  return { text, glyphs };
}

function union(glyphs: (Glyph | null)[], from: number, to: number): Rect | null {
  let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
  for (let i = from; i < to; i++) {
    const g = glyphs[i];
    if (!g) continue;
    x0 = Math.min(x0, g.rect.x);
    y0 = Math.min(y0, g.rect.y);
    x1 = Math.max(x1, g.rect.x + g.rect.w);
    y1 = Math.max(y1, g.rect.y + g.rect.h);
  }
  return x1 > x0 ? { x: x0, y: y0, w: x1 - x0, h: y1 - y0 } : null;
}

type Found = Omit<Suggestion, "id">;

export function matchLine(line: Detection["lines"][number]): Found[] {
  const { text, glyphs } = lineText(line.words);
  const taken = new Array(text.length).fill(false);
  const out: Found[] = [];
  for (const rule of RULES) {
    rule.re.lastIndex = 0;
    for (const m of text.matchAll(rule.re)) {
      let part = rule.group ? m[rule.group] : m[0];
      if (!part) continue;
      let start = m.index! + (rule.group ? m[0].indexOf(part) : 0);
      if (rule.check) {
        const kept = rule.check(part.trim());
        if (!kept) continue;
        start += part.indexOf(kept);
        part = kept;
      }
      const end = start + part.length;
      if (taken.slice(start, end).some(Boolean)) continue;
      const rect = union(glyphs, start, end);
      if (!rect) continue;
      taken.fill(true, start, end);
      out.push({ kind: rule.kind, text: part.trim(), rect });
    }
  }
  return out;
}

/** Drop repeats (overlapping OCR tiles) and boxes inside a bigger one. */
function dedupe(list: Found[]): Suggestion[] {
  const area = (r: Rect) => r.w * r.h;
  const sorted = [...list].sort((a, b) => area(b.rect) - area(a.rect));
  const kept: Found[] = [];
  for (const s of sorted) {
    const inside = kept.some((k) => {
      const ix = Math.max(0, Math.min(k.rect.x + k.rect.w, s.rect.x + s.rect.w) - Math.max(k.rect.x, s.rect.x));
      const iy = Math.max(0, Math.min(k.rect.y + k.rect.h, s.rect.y + s.rect.h) - Math.max(k.rect.y, s.rect.y));
      return ix * iy > 0.6 * area(s.rect);
    });
    if (!inside) kept.push(s);
  }
  // Reading order: top to bottom, then left to right.
  kept.sort((a, b) => (Math.abs(a.rect.y - b.rect.y) > Math.min(a.rect.h, b.rect.h) / 2 ? a.rect.y - b.rect.y : a.rect.x - b.rect.x));
  return kept.map((s, id) => ({ ...s, id }));
}

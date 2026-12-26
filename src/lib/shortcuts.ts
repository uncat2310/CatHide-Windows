export type Action =
  | "toolMosaic" | "toolRectangle" | "toolEraser" | "autoDetect" | "ocrText" | "translate" | "palette"
  | "openImage" | "exportCurrent" | "copyResult" | "pasteImage" | "undo" | "redo"
  | "previousImage" | "nextImage" | "zoomIn" | "zoomOut" | "zoomFit";

export interface Combo {
  /** KeyboardEvent.key, lower-cased ("b", "[", "arrowleft", "delete"…); "" = not set. */
  key: string;
  ctrl?: boolean;
  shift?: boolean;
  alt?: boolean;
}

// Keys shared with the native selection toolbar use the same saved index in both modes.
export const SNIP_KEY_DEFAULTS = [..."OTPLREAC"].map((c) => c.charCodeAt(0));
export const SNIP_KEY_TITLES = ["识别文字", "翻译", "贴图", "长截图", "录屏", "精修", "自动打码", "取色"];
const MASK_KEY = 6;

export const ACTIONS: { id: Action; title: string; def: Combo; shared?: number }[] = [
  { id: "toolMosaic", title: "涂抹打码", def: { key: "b" } },
  { id: "toolRectangle", title: "框选打码", def: { key: "r" } },
  { id: "toolEraser", title: "橡皮擦", def: { key: "e" } },
  { id: "autoDetect", title: SNIP_KEY_TITLES[6], def: { key: "a" }, shared: MASK_KEY },
  { id: "ocrText", title: SNIP_KEY_TITLES[0], def: { key: "o" }, shared: 0 },
  { id: "translate", title: SNIP_KEY_TITLES[1], def: { key: "t" }, shared: 1 },
  { id: "palette", title: SNIP_KEY_TITLES[7], def: { key: "c" }, shared: 7 },
  { id: "openImage", title: "打开文件", def: { key: "o", ctrl: true } },
  { id: "exportCurrent", title: "导出当前文件", def: { key: "s", ctrl: true } },
  { id: "undo", title: "撤销", def: { key: "z", ctrl: true } },
  { id: "redo", title: "重做", def: { key: "y", ctrl: true } },
  { id: "copyResult", title: "复制结果", def: { key: "c", ctrl: true } },
  { id: "pasteImage", title: "粘贴图片", def: { key: "v", ctrl: true } },
  { id: "previousImage", title: "上一张 / 上一页", def: { key: "arrowleft", ctrl: true } },
  { id: "nextImage", title: "下一张 / 下一页", def: { key: "arrowright", ctrl: true } },
  { id: "zoomIn", title: "放大", def: { key: "=", ctrl: true } },
  { id: "zoomOut", title: "缩小", def: { key: "-", ctrl: true } },
  { id: "zoomFit", title: "适应窗口", def: { key: "0", ctrl: true } },
];

const snipCombo = (code: number): Combo => ({ key: code ? String.fromCharCode(code).toLowerCase() : "" });
const MODIFIERS = new Set(["control", "shift", "alt", "meta", "os", "capslock", "tab", "escape"]);

const sameCombo = (a: Combo, b: Combo) => a.key === b.key && !!a.ctrl === !!b.ctrl && !!a.shift === !!b.shift && !!a.alt === !!b.alt;

/** Combo for a key press, or null for a bare modifier / reserved key. Ctrl+, opens settings. */
export function comboFromEvent(e: KeyboardEvent): Combo | null {
  const key = e.key.toLowerCase();
  if (MODIFIERS.has(key) || (key === "," && (e.ctrlKey || e.metaKey))) return null;
  return { key: key === "+" ? "=" : key, ctrl: e.ctrlKey || e.metaKey, shift: e.shiftKey, alt: e.altKey };
}

export function matches(e: KeyboardEvent, c: Combo) {
  if (!c.key) return false;
  // With a Chinese / Japanese input method on, letter keys arrive as "Process": use the key's
  // position instead ("KeyT" → "t", "Digit1" → "1").
  const k = e.key === "Process" || e.isComposing ? e.code.replace(/^(Key|Digit)/, "").toLowerCase() : e.key.toLowerCase();
  const key = k === "+" ? "=" : k;
  return key === c.key && (e.ctrlKey || e.metaKey) === !!c.ctrl && e.shiftKey === !!c.shift && e.altKey === !!c.alt;
}

const KEY_LABEL: Record<string, string> = {
  arrowleft: "←", arrowright: "→", arrowup: "↑", arrowdown: "↓", delete: "Delete", backspace: "Backspace",
  enter: "Enter", " ": "Space", home: "Home", end: "End", pageup: "PageUp", pagedown: "PageDown", insert: "Insert",
};

/** "Ctrl+Shift+S", "B", "Ctrl+←"; "未设置" when empty. */
export function formatCombo(c: Combo) {
  if (!c.key) return "未设置";
  const parts = [c.ctrl && "Ctrl", c.alt && "Alt", c.shift && "Shift"].filter(Boolean) as string[];
  parts.push(KEY_LABEL[c.key] ?? (c.key.length === 1 ? c.key.toUpperCase() : c.key[0].toUpperCase() + c.key.slice(1)));
  return parts.join("+");
}

export function editorShortcuts(keys: number[]) {
  const combos = Object.fromEntries(ACTIONS.map(({ id, shared, def }) =>
    [id, shared !== undefined && keys[shared] !== undefined ? snipCombo(keys[shared]) : def],
  )) as Record<Action, Combo>;
  return {
    combo: (id: Action) => combos[id],
    matches: (id: Action, e: KeyboardEvent) => matches(e, combos[id])
      || (id === "redo" && matches(e, { key: "z", ctrl: true, shift: true })),
    label: (id: Action) => formatCombo(combos[id]),
    hint: (id: Action, title: string) => combos[id].key ? title + " (" + formatCombo(combos[id]) + ")" : title,
  };
}

/** Recording and restoring a single key both swap occupied assignments. Check the resulting
 * mapping, because even changing a screenshot-only action can displace a shared one. */
export function assignSnipKey(current: number[], index: number, code: number) {
  const keys = [...current];
  const other = code ? keys.indexOf(code) : -1;
  if (other >= 0) keys[other] = keys[index];
  keys[index] = code;
  const name = code ? String.fromCharCode(code) : "";
  for (const { shared, title } of ACTIONS) {
    if (shared === undefined) continue;
    const fixed = ACTIONS.find((a) => a.shared === undefined && sameCombo(a.def, snipCombo(keys[shared])));
    if (fixed) {
      return { keys: null, note: `精修中 ${String.fromCharCode(keys[shared])} 已用于「${fixed.title}」，不能分给「${title}」` };
    }
  }
  const note = other >= 0 && other !== index
    ? `${name} 已分给「${SNIP_KEY_TITLES[index]}」，「${SNIP_KEY_TITLES[other]}」${keys[other] ? "改用 " + String.fromCharCode(keys[other]) : "已清空"}`
    : null;
  return { keys, note };
}

/** Before 3.4.9 the editor could override just its own automatic masking shortcut. */
export function migrateMaskKey(current: number[], legacy?: Combo) {
  if (current[MASK_KEY] !== SNIP_KEY_DEFAULTS[MASK_KEY] || !legacy || legacy.ctrl || legacy.shift || legacy.alt ||
      typeof legacy.key !== "string" || !/^[A-Za-z0-9]$/.test(legacy.key)) return current;
  const code = legacy.key.toUpperCase().charCodeAt(0);
  if (current.includes(code)) return current;
  return assignSnipKey(current, MASK_KEY, code).keys ?? current;
}

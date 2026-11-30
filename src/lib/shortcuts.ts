import { useCallback, useState } from "react";

// Same actions and defaults as AppShortcutAction in ShortcutPreferences.swift (⌘ → Ctrl).

export type Action =
  | "toolMosaic" | "toolRectangle" | "toolEraser" | "toolPen" | "toolArrow" | "toggleCrop" | "autoDetect" | "ocrText" | "translate" | "brushSmaller" | "brushLarger"
  | "openImage" | "removeCurrentImage" | "closeToHome" | "exportCurrent" | "batchExport" | "smartCompress"
  | "undo" | "redo" | "clearAll" | "copyResult" | "pasteImage"
  | "previousImage" | "nextImage" | "zoomIn" | "zoomOut" | "zoomFit" | "zoomActual";

export interface Combo {
  /** KeyboardEvent.key, lower-cased ("b", "[", "arrowleft", "delete"…); "" = not set. */
  key: string;
  ctrl?: boolean;
  shift?: boolean;
  alt?: boolean;
}

export const GROUPS = [
  { id: "tools", title: "工具" },
  { id: "file", title: "文件" },
  { id: "edit", title: "编辑" },
  { id: "view", title: "视图" },
] as const;

export const ACTIONS: { id: Action; title: string; group: (typeof GROUPS)[number]["id"]; def: Combo }[] = [
  { id: "toolMosaic", title: "涂抹打码", group: "tools", def: { key: "b" } },
  { id: "toolRectangle", title: "框选打码", group: "tools", def: { key: "r" } },
  { id: "toolEraser", title: "橡皮擦", group: "tools", def: { key: "e" } },
  { id: "toolPen", title: "画笔", group: "tools", def: { key: "p" } },
  { id: "toolArrow", title: "箭头", group: "tools", def: { key: "l" } },
  { id: "toggleCrop", title: "裁剪图片", group: "tools", def: { key: "c" } },
  { id: "autoDetect", title: "自动识别敏感信息", group: "tools", def: { key: "a" } },
  { id: "ocrText", title: "识别图中文字", group: "tools", def: { key: "o" } },
  { id: "translate", title: "翻译图中文字", group: "tools", def: { key: "t" } },
  { id: "brushSmaller", title: "减小笔刷", group: "tools", def: { key: "[" } },
  { id: "brushLarger", title: "增大笔刷", group: "tools", def: { key: "]" } },
  { id: "openImage", title: "打开文件", group: "file", def: { key: "o", ctrl: true } },
  { id: "removeCurrentImage", title: "移除当前图片或页", group: "file", def: { key: "delete", ctrl: true } },
  { id: "closeToHome", title: "返回主界面", group: "file", def: { key: "w", ctrl: true, shift: true } },
  { id: "exportCurrent", title: "导出当前文件", group: "file", def: { key: "s", ctrl: true } },
  { id: "batchExport", title: "批量导出", group: "file", def: { key: "s", ctrl: true, shift: true } },
  { id: "smartCompress", title: "智能压缩", group: "file", def: { key: "s", ctrl: true, alt: true } },
  { id: "undo", title: "撤销", group: "edit", def: { key: "z", ctrl: true } },
  { id: "redo", title: "重做", group: "edit", def: { key: "y", ctrl: true } },
  { id: "clearAll", title: "清空打码", group: "edit", def: { key: "k", ctrl: true, shift: true } },
  { id: "copyResult", title: "复制结果", group: "edit", def: { key: "c", ctrl: true } },
  { id: "pasteImage", title: "粘贴图片", group: "edit", def: { key: "v", ctrl: true } },
  { id: "previousImage", title: "上一张 / 上一页", group: "view", def: { key: "arrowleft", ctrl: true } },
  { id: "nextImage", title: "下一张 / 下一页", group: "view", def: { key: "arrowright", ctrl: true } },
  { id: "zoomIn", title: "放大", group: "view", def: { key: "=", ctrl: true } },
  { id: "zoomOut", title: "缩小", group: "view", def: { key: "-", ctrl: true } },
  { id: "zoomFit", title: "适应窗口", group: "view", def: { key: "0", ctrl: true } },
  { id: "zoomActual", title: "实际大小", group: "view", def: { key: "1", ctrl: true } },
];

const STORAGE = "catHide.customShortcuts.v1";
const DEFAULTS = Object.fromEntries(ACTIONS.map((a) => [a.id, a.def])) as Record<Action, Combo>;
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

function load(): Partial<Record<Action, Combo>> {
  try {
    return JSON.parse(localStorage.getItem(STORAGE) || "{}");
  } catch {
    return {};
  }
}

export interface ShortcutStore {
  combo: (a: Action) => Combo;
  /** Display string for tooltips, e.g. "Ctrl+S". */
  label: (a: Action) => string;
  /** Assign; an action already using this combo falls back to its default (or none if that clashes too). */
  set: (a: Action, c: Combo) => { action: Action; cleared: boolean } | null;
  reset: (a: Action) => void;
  resetAll: () => void;
  isCustom: (a: Action) => boolean;
}

export function useShortcuts(): ShortcutStore {
  const [overrides, setOverrides] = useState(load);
  const persist = useCallback((next: Partial<Record<Action, Combo>>) => {
    setOverrides(next);
    try {
      localStorage.setItem(STORAGE, JSON.stringify(next));
    } catch {
      /* kept for this session only */
    }
  }, []);
  const combo = useCallback((a: Action) => overrides[a] ?? DEFAULTS[a], [overrides]);

  return {
    combo,
    label: (a) => formatCombo(combo(a)),
    isCustom: (a) => !!overrides[a] && !sameCombo(overrides[a]!, DEFAULTS[a]),
    set: (a, c) => {
      const next = { ...overrides, [a]: c };
      const clash = ACTIONS.find((x) => x.id !== a && sameCombo(next[x.id] ?? DEFAULTS[x.id], c));
      const cleared = !!clash && sameCombo(DEFAULTS[clash.id], c);
      if (clash) next[clash.id] = cleared ? { key: "" } : DEFAULTS[clash.id];
      persist(next);
      return clash ? { action: clash.id, cleared } : null;
    },
    reset: (a) => {
      const next = { ...overrides };
      delete next[a];
      persist(next);
    },
    resetAll: () => persist({}),
  };
}

export const actionTitle = (a: Action) => ACTIONS.find((x) => x.id === a)!.title;

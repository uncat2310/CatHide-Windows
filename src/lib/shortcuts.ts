import { useCallback, useState } from "react";

// Same actions and defaults as AppShortcutAction in ShortcutPreferences.swift (⌘ → Ctrl).

// One shortcut per main function; everything else is a click away. The editable ones are listed
// in settings; the rest are the usual Ctrl combinations.
export type Action =
  | "toolMosaic" | "toolRectangle" | "toolEraser" | "autoDetect" | "ocrText" | "translate"
  | "openImage" | "exportCurrent" | "copyResult" | "pasteImage" | "undo" | "redo"
  | "previousImage" | "nextImage" | "zoomIn" | "zoomOut" | "zoomFit";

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

/** `editable`: listed in settings, where it can be changed; the rest keep their default keys. */
export const ACTIONS: { id: Action; title: string; group: (typeof GROUPS)[number]["id"]; def: Combo; editable?: true }[] = [
  { id: "toolMosaic", title: "涂抹打码", group: "tools", def: { key: "b" }, editable: true },
  { id: "toolRectangle", title: "框选打码", group: "tools", def: { key: "r" }, editable: true },
  { id: "toolEraser", title: "橡皮擦", group: "tools", def: { key: "e" }, editable: true },
  { id: "autoDetect", title: "自动识别敏感信息", group: "tools", def: { key: "a" }, editable: true },
  { id: "ocrText", title: "识别图中文字", group: "tools", def: { key: "o" }, editable: true },
  { id: "translate", title: "翻译图中文字", group: "tools", def: { key: "t" }, editable: true },
  { id: "openImage", title: "打开文件", group: "file", def: { key: "o", ctrl: true } },
  { id: "exportCurrent", title: "导出当前文件", group: "file", def: { key: "s", ctrl: true }, editable: true },
  { id: "undo", title: "撤销", group: "edit", def: { key: "z", ctrl: true } },
  { id: "redo", title: "重做", group: "edit", def: { key: "y", ctrl: true } },
  { id: "copyResult", title: "复制结果", group: "edit", def: { key: "c", ctrl: true }, editable: true },
  { id: "pasteImage", title: "粘贴图片", group: "edit", def: { key: "v", ctrl: true } },
  { id: "previousImage", title: "上一张 / 上一页", group: "view", def: { key: "arrowleft", ctrl: true } },
  { id: "nextImage", title: "下一张 / 下一页", group: "view", def: { key: "arrowright", ctrl: true } },
  { id: "zoomIn", title: "放大", group: "view", def: { key: "=", ctrl: true } },
  { id: "zoomOut", title: "缩小", group: "view", def: { key: "-", ctrl: true } },
  { id: "zoomFit", title: "适应窗口", group: "view", def: { key: "0", ctrl: true } },
];

/** The few shortcuts settings offers to change. */
export const EDITABLE = ACTIONS.filter((a) => a.editable);
const isEditable = (a: Action) => EDITABLE.some((x) => x.id === a);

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
  const combo = useCallback(
    (a: Action) => {
      if (isEditable(a)) return overrides[a] ?? DEFAULTS[a];
      // A fixed shortcut steps aside when the user gave its key to one of the editable ones.
      const taken = EDITABLE.some((x) => sameCombo(overrides[x.id] ?? DEFAULTS[x.id], DEFAULTS[a]));
      return taken ? { key: "" } : DEFAULTS[a];
    },
    [overrides],
  );

  return {
    combo,
    label: (a) => formatCombo(combo(a)),
    isCustom: (a) => !!overrides[a] && !sameCombo(overrides[a]!, DEFAULTS[a]),
    set: (a, c) => {
      const next = { ...overrides, [a]: c };
      const clash = EDITABLE.find((x) => x.id !== a && sameCombo(next[x.id] ?? DEFAULTS[x.id], c)) ?? ACTIONS.find((x) => !x.editable && sameCombo(DEFAULTS[x.id], c));
      if (clash && !clash.editable) {
        persist(next);
        return { action: clash.id, cleared: true };
      }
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

import { useCallback, useEffect, useState } from "react";
import { inTauri } from "./platform";

// Same actions and defaults as AppShortcutAction in ShortcutPreferences.swift (⌘ → Ctrl).

// One shortcut per main function; everything else is a click away. Only the main functions can be
// changed: 识别文字 / 翻译 share the screenshot overlay's keys (settings → 快捷键), 自动识别 is set
// here; the tools and the Ctrl combinations keep their usual keys.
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

/** `editable`: changed in settings (自动识别 only); `shared`: follows the screenshot key of that index. */
export const ACTIONS: { id: Action; title: string; group: (typeof GROUPS)[number]["id"]; def: Combo; editable?: true; shared?: number }[] = [
  { id: "toolMosaic", title: "涂抹打码", group: "tools", def: { key: "b" } },
  { id: "toolRectangle", title: "框选打码", group: "tools", def: { key: "r" } },
  { id: "toolEraser", title: "橡皮擦", group: "tools", def: { key: "e" } },
  { id: "autoDetect", title: "自动识别打码", group: "tools", def: { key: "a" }, editable: true },
  { id: "ocrText", title: "识别文字", group: "tools", def: { key: "o" }, shared: 0 },
  { id: "translate", title: "翻译", group: "tools", def: { key: "t" }, shared: 1 },
  { id: "openImage", title: "打开文件", group: "file", def: { key: "o", ctrl: true } },
  { id: "exportCurrent", title: "导出当前文件", group: "file", def: { key: "s", ctrl: true } },
  { id: "undo", title: "撤销", group: "edit", def: { key: "z", ctrl: true } },
  { id: "redo", title: "重做", group: "edit", def: { key: "y", ctrl: true } },
  { id: "copyResult", title: "复制结果", group: "edit", def: { key: "c", ctrl: true } },
  { id: "pasteImage", title: "粘贴图片", group: "edit", def: { key: "v", ctrl: true } },
  { id: "previousImage", title: "上一张 / 上一页", group: "view", def: { key: "arrowleft", ctrl: true } },
  { id: "nextImage", title: "下一张 / 下一页", group: "view", def: { key: "arrowright", ctrl: true } },
  { id: "zoomIn", title: "放大", group: "view", def: { key: "=", ctrl: true } },
  { id: "zoomOut", title: "缩小", group: "view", def: { key: "-", ctrl: true } },
  { id: "zoomFit", title: "适应窗口", group: "view", def: { key: "0", ctrl: true } },
];

/** The shortcut settings offers to change here (the others follow the screenshot keys). */
export const EDITABLE = ACTIONS.filter((a) => a.editable);
const isEditable = (a: Action) => EDITABLE.some((x) => x.id === a);
/** Settings tells the open windows when the screenshot keys change (they are kept on the Rust side). */
export const SNIP_KEYS_EVENT = "cathide-snip-keys";
/** A screenshot key (a Windows key code: A–Z, 0–9) as a shortcut. */
export const snipCombo = (code: number): Combo => ({ key: String.fromCharCode(code).toLowerCase() });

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
  /** Which other action already uses this combo in the editor, if any. */
  owner: (c: Combo, except: Action[]) => Action | null;
  /** Assign; refused (with the action that has it) when the combo is already in use. */
  set: (a: Action, c: Combo) => Action | null;
  reset: (a: Action) => void;
  resetAll: () => void;
  isCustom: (a: Action) => boolean;
}

export function useShortcuts(): ShortcutStore {
  const [overrides, setOverrides] = useState(load);
  // 识别文字 / 翻译: the screenshot overlay's keys, so both places use the same key.
  const [shared, setShared] = useState<number[] | null>(null);
  useEffect(() => {
    if (!inTauri) return;
    void import("@tauri-apps/api/core").then(({ invoke }) => invoke<{ snipKeys?: number[] }>("app_prefs").then((p) => p?.snipKeys && setShared(p.snipKeys), () => undefined));
    const on = (e: Event) => setShared((e as CustomEvent<number[]>).detail);
    window.addEventListener(SNIP_KEYS_EVENT, on);
    return () => window.removeEventListener(SNIP_KEYS_EVENT, on);
  }, []);
  const persist = useCallback((next: Partial<Record<Action, Combo>>) => {
    setOverrides(next);
    try {
      localStorage.setItem(STORAGE, JSON.stringify(next));
    } catch {
      /* kept for this session only */
    }
  }, []);
  const combo = useCallback(
    (a: Action): Combo => {
      const def = ACTIONS.find((x) => x.id === a)!;
      if (def.shared !== undefined) return shared?.[def.shared] ? snipCombo(shared[def.shared]) : DEFAULTS[a];
      if (isEditable(a)) return overrides[a] ?? DEFAULTS[a];
      // A fixed shortcut steps aside if an older custom key took it.
      const taken = EDITABLE.some((x) => sameCombo(overrides[x.id] ?? DEFAULTS[x.id], DEFAULTS[a]));
      return taken ? { key: "" } : DEFAULTS[a];
    },
    [overrides, shared],
  );
  const owner = (c: Combo, except: Action[]) => ACTIONS.find((x) => !except.includes(x.id) && sameCombo(combo(x.id), c))?.id ?? null;

  return {
    combo,
    label: (a) => formatCombo(combo(a)),
    owner,
    isCustom: (a) => !!overrides[a] && !sameCombo(overrides[a]!, DEFAULTS[a]),
    set: (a, c) => {
      const taken = owner(c, [a]);
      if (taken) return taken;
      persist({ ...overrides, [a]: c });
      return null;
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

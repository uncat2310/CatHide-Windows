import { useCallback, useEffect, useState } from "react";
import { inTauri } from "./platform";

/** The system-wide screenshot hotkey (Windows; kept on the Rust side so it works from the tray). */
export interface SnipHotkey {
  /** False outside the Windows app. */
  available: boolean;
  label: string;
  defaultLabel: string;
  enabled: boolean;
  /** False when another program already owns the combination. */
  ok: boolean;
  /** Suspend while recording a new combination, so pressing the current one doesn't start a screenshot. */
  pause: () => void;
  /** Back to the saved hotkey (recording cancelled). */
  restore: () => void;
  set: (e: KeyboardEvent, label: string) => void;
  setDefault: () => void;
  disable: () => void;
}

const DEFAULTS = { snip: { mods: 0, vk: 0x70, label: "F1" }, select: { mods: 3, vk: 0x44, label: "Ctrl+Alt+D" } };

interface State {
  label: string;
  enabled: boolean;
  ok: boolean;
}

// Windows acknowledges both registrations on the same message loop. Preserve
// pause → save/restore order, including rapid focus changes and a reset of both keys.
let pending: Promise<unknown> = Promise.resolve();
function call(cmd: string, args?: Record<string, unknown>) {
  const result = pending.then(async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<State | null>(cmd, args);
  });
  pending = result.catch(() => undefined);
  return result;
}

/** `kind`: the screenshot hotkey (default F1) or 划词翻译's (default Ctrl+Alt+D). */
export function useSnipHotkey(kind: "snip" | "select" = "snip"): SnipHotkey {
  const [state, setState] = useState<State | null>(null);
  const get = kind === "snip" ? "snip_hotkey" : "select_hotkey";
  const put = kind === "snip" ? "set_snip_hotkey" : "set_select_hotkey";
  const def = DEFAULTS[kind];
  useEffect(() => {
    if (inTauri) void call(get).then(setState);
  }, [get]);
  const apply = useCallback((mods: number, vk: number | null, label: string, save: boolean) => {
    void call(put, { mods, vk, label, save }).then((s) => save || vk === null ? setState(s) : undefined);
  }, [put]);
  return {
    available: !!state,
    defaultLabel: def.label,
    label: state?.label ?? def.label,
    enabled: state?.enabled ?? false,
    ok: state?.ok ?? true,
    pause: () => apply(0, 0, "", false),
    restore: () => apply(0, null, "", false),
    set: (e, label) => apply((e.altKey ? 1 : 0) | (e.ctrlKey ? 2 : 0) | (e.shiftKey ? 4 : 0), e.keyCode, label, true),
    setDefault: () => apply(def.mods, def.vk, def.label, true),
    disable: () => apply(0, 0, "未设置", true),
  };
}

/** A key that may stand alone as a system-wide hotkey (anything else needs Ctrl, Alt or Shift). */
export function standaloneKey(e: KeyboardEvent) {
  return /^F([1-9]|1[0-9]|2[0-4])$/.test(e.key) || e.key === "PrintScreen" || e.key === "Pause";
}

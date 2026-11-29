import { useCallback, useEffect, useState } from "react";
import { inTauri } from "./platform";

/** The system-wide screenshot hotkey (Windows; kept on the Rust side so it works from the tray). */
export interface SnipHotkey {
  /** False outside the Windows app. */
  available: boolean;
  label: string;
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

interface State {
  label: string;
  enabled: boolean;
  ok: boolean;
}

async function call(cmd: string, args?: Record<string, unknown>) {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<State | null>(cmd, args);
}

export function useSnipHotkey(): SnipHotkey {
  const [state, setState] = useState<State | null>(null);
  useEffect(() => {
    if (inTauri) void call("snip_hotkey").then(setState);
  }, []);
  const apply = useCallback((mods: number, vk: number | null, label: string, save: boolean) => {
    void call("set_snip_hotkey", { mods, vk, label, save }).then((s) => save || vk === null ? setState(s) : undefined);
  }, []);
  return {
    available: !!state,
    label: state?.label ?? "F1",
    enabled: state?.enabled ?? false,
    ok: state?.ok ?? true,
    pause: () => apply(0, 0, "", false),
    restore: () => apply(0, null, "", false),
    set: (e, label) => apply((e.altKey ? 1 : 0) | (e.ctrlKey ? 2 : 0) | (e.shiftKey ? 4 : 0), e.keyCode, label, true),
    setDefault: () => apply(0, 0x70, "F1", true),
    disable: () => apply(0, 0, "未设置", true),
  };
}

/** A key that may stand alone as a system-wide hotkey (anything else needs Ctrl, Alt or Shift). */
export function standaloneKey(e: KeyboardEvent) {
  return /^F([1-9]|1[0-9]|2[0-4])$/.test(e.key) || e.key === "PrintScreen" || e.key === "Pause";
}

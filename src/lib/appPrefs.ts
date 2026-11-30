import { useCallback, useEffect, useState } from "react";
import { inTauri } from "./platform";

/** App-wide switches kept on the Rust side (Windows): they matter before any window exists. */
export interface AppPrefs {
  /** False outside the Windows app. */
  available: boolean;
  /** Copied / saved screenshots get rounded corners. */
  rounded: boolean;
  /** Icon in the notification area. */
  tray: boolean;
  /** Starts (in the background) when the user signs in. */
  autostart: boolean;
  /** 自动检查更新 (off by default). */
  autoUpdate: boolean;
  /** Rounded corners filled with the screenshot's edge colour (for Telegram & co). */
  cornerFill: boolean;
  /** This build's version. */
  version: string;
  /** Last failure, e.g. the registry refused the autostart entry. */
  message: string | null;
  set: (name: PrefName, on: boolean) => void;
}

export type PrefName = "rounded" | "tray" | "autostart" | "autoUpdate" | "cornerFill";

type State = Omit<AppPrefs, "available" | "message" | "set">;

export function useAppPrefs(): AppPrefs {
  const [state, setState] = useState<State | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  useEffect(() => {
    if (!inTauri) return;
    void import("@tauri-apps/api/core").then(({ invoke }) => invoke<State>("app_prefs").then(setState, () => undefined));
  }, []);
  const set = useCallback((name: PrefName, on: boolean) => {
    setState((s) => (s ? { ...s, [name]: on } : s));
    setMessage(null);
    void import("@tauri-apps/api/core").then(({ invoke }) =>
      invoke<State>("set_app_pref", { name, on }).then(setState, (e) => {
        setMessage(String(e));
        void invoke<State>("app_prefs").then(setState);
      }),
    );
  }, []);
  return {
    available: !!state,
    rounded: state?.rounded ?? true,
    tray: state?.tray ?? true,
    autostart: state?.autostart ?? false,
    autoUpdate: state?.autoUpdate ?? false,
    cornerFill: state?.cornerFill ?? false,
    version: state?.version ?? "",
    message,
    set,
  };
}

import { useCallback, useEffect, useState } from "react";
import { inTauri } from "./platform";

/** App-wide switches kept on the Rust side (Windows): they matter before any window exists. */
export interface AppPrefs {
  /** False outside the Windows app. */
  available: boolean;
  /** Icon in the notification area. */
  tray: boolean;
  /** Starts (in the background) when the user signs in. */
  autostart: boolean;
  /** 自动检查更新 (off by default). */
  autoUpdate: boolean;
  /** 在管理员窗口里也能用快捷键: an elevated helper holds the hotkeys. */
  adminHotkeys: boolean;
  /** Waiting for the administrator prompt / the helper. */
  adminBusy: boolean;
  /** Why turning it on did not work. */
  adminMessage: string | null;
  setAdminHotkeys: (on: boolean) => void;
  /** This build's version. */
  version: string;
  /** Last failure, e.g. the registry refused the autostart entry. */
  message: string | null;
  set: (name: PrefName, on: boolean) => void;
}

export type PrefName = "tray" | "autostart" | "autoUpdate";

type State = Omit<AppPrefs, "available" | "message" | "set" | "adminBusy" | "adminMessage" | "setAdminHotkeys">;

export function useAppPrefs(): AppPrefs {
  const [state, setState] = useState<State | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [adminBusy, setAdminBusy] = useState(false);
  const [adminMessage, setAdminMessage] = useState<string | null>(null);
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
  const setAdminHotkeys = useCallback((on: boolean) => {
    setAdminBusy(true);
    setAdminMessage(null);
    void import("@tauri-apps/api/core").then(({ invoke }) =>
      invoke<State>("set_admin_hotkeys", { on })
        .then(setState, (e) => {
          setAdminMessage(String(e));
          return invoke<State>("app_prefs").then(setState);
        })
        .finally(() => setAdminBusy(false)),
    );
  }, []);
  return {
    available: !!state,
    adminHotkeys: state?.adminHotkeys ?? false,
    adminBusy,
    adminMessage,
    setAdminHotkeys,
    tray: state?.tray ?? true,
    autostart: state?.autostart ?? false,
    autoUpdate: state?.autoUpdate ?? false,
    version: state?.version ?? "",
    message,
    set,
  };
}

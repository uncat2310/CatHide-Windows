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
  /** 录屏画质: 0 小文件, 1 标准, 2 清晰, 3 2K 60, 4 2K 120. */
  recQuality: number;
  /** 录屏声音: what the speakers play, the microphone (either, both or none). */
  recSystem: boolean;
  recMic: boolean;
  /** 倒计时 before recording, in seconds (0 = none). */
  recCountdown: number;
  /** The mouse in recordings: 0 pointer, 1 pointer and clicks, 2 none. */
  recCursor: number;
  setRecord: (change: Partial<RecordPrefs>) => void;
  /** The screenshot overlay's own keys (识别文字, 翻译, 贴图, 长截图, 录屏, 精修), as key codes (A–Z / 0–9). */
  snipKeys: number[];
  setSnipKeys: (keys: number[]) => void;
  /** Where recordings are saved, and whether the user chose it. */
  recDir: string;
  recDirCustom: boolean;
  pickRecordDir: () => void;
  resetRecordDir: () => void;
  openRecordDir: () => void;
  /** Why the folder could not be opened. */
  recMessage: string | null;
  /** This build's version. */
  version: string;
  /** Last failure, e.g. the registry refused the autostart entry. */
  message: string | null;
  set: (name: PrefName, on: boolean) => void;
}

export type PrefName = "tray" | "autostart" | "autoUpdate";

/** O T P L R E A: 识别文字, 翻译, 贴图, 长截图, 录屏, 精修, 自动打码. */
export const SNIP_KEY_DEFAULTS = [..."OTPLREA"].map((c) => c.charCodeAt(0));
export const SNIP_KEY_TITLES = ["识别文字", "翻译", "贴图", "长截图", "录屏", "送进猫猫藏藏精修", "自动打码（截图）"];

export type RecordPrefs = Pick<AppPrefs, "recQuality" | "recSystem" | "recMic" | "recCountdown" | "recCursor">;

type State = Omit<AppPrefs, "available" | "message" | "set" | "adminBusy" | "adminMessage" | "setAdminHotkeys" | "setRecord" | "setSnipKeys" | "pickRecordDir" | "resetRecordDir" | "openRecordDir" | "recMessage">;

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
  const setRecord = useCallback((change: Partial<RecordPrefs>) => {
    setState((s) => {
      if (!s) return s;
      const n = { ...s, ...change };
      void import("@tauri-apps/api/core").then(({ invoke }) =>
        invoke<State>("set_record_prefs", { quality: n.recQuality, system: n.recSystem, mic: n.recMic, countdown: n.recCountdown, cursor: n.recCursor }).then(setState, () => undefined),
      );
      return n;
    });
  }, []);
  const setSnipKeys = useCallback((keys: number[]) => {
    setState((s) => (s ? { ...s, snipKeys: keys } : s));
    window.dispatchEvent(new CustomEvent("cathide-snip-keys", { detail: keys }));
    void import("@tauri-apps/api/core").then(({ invoke }) => invoke<State>("set_snip_keys", { keys }).then(setState, () => undefined));
  }, []);
  const [recMessage, setRecMessage] = useState<string | null>(null);
  const recDirCall = useCallback((cmd: string) => {
    setRecMessage(null);
    void import("@tauri-apps/api/core").then(({ invoke }) =>
      invoke<State | null>(cmd).then(
        (s) => s && setState(s),
        (e) => setRecMessage(String(e)),
      ),
    );
  }, []);
  return {
    available: !!state,
    recDir: state?.recDir ?? "",
    recDirCustom: state?.recDirCustom ?? false,
    recMessage,
    pickRecordDir: () => recDirCall("pick_record_dir"),
    resetRecordDir: () => recDirCall("reset_record_dir"),
    openRecordDir: () => recDirCall("open_record_dir"),
    recQuality: state?.recQuality ?? 1,
    recSystem: state?.recSystem ?? true,
    recMic: state?.recMic ?? false,
    snipKeys: state?.snipKeys ?? SNIP_KEY_DEFAULTS,
    setSnipKeys,
    recCountdown: state?.recCountdown ?? 0,
    recCursor: state?.recCursor ?? 0,
    setRecord,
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

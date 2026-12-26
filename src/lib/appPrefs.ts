import { useCallback, useEffect, useRef, useState } from "react";
import { inTauri } from "./platform";
import { migrateMaskKey, SNIP_KEY_DEFAULTS } from "./shortcuts";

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
  backgroundInstall: boolean;
  /** 在管理员窗口里也能用快捷键: an elevated helper holds the hotkeys. */
  adminHotkeys: boolean;
  /** Waiting for the administrator prompt / the helper. */
  adminBusy: boolean;
  /** Why turning it on did not work. */
  adminMessage: string | null;
  setAdminHotkeys: (on: boolean) => void;
  recProfiles: [height: number, fps: number, h264MB: number, hevcMB: number][];
  recHevc: boolean;
  recQuality: number;
  /** 录屏声音: what the speakers play, the microphone (either, both or none). */
  recSystem: boolean;
  recMic: boolean;
  /** 倒计时 before recording, in seconds (0 = none). */
  recCountdown: number;
  /** The mouse in recordings: 0 pointer, 1 pointer and clicks, 2 none. */
  recCursor: number;
  setRecord: (change: Partial<RecordPrefs>) => void;
  /** The screenshot overlay's own keys (识别文字, 翻译, 贴图, 长截图, 录屏, 精修, 自动打码), as key codes (A–Z / 0–9). */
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

export type PrefName = "tray" | "autostart" | "autoUpdate" | "backgroundInstall";

export type RecordPrefs = Pick<AppPrefs, "recHevc" | "recQuality" | "recSystem" | "recMic" | "recCountdown" | "recCursor">;

type State = Omit<AppPrefs, "available" | "message" | "set" | "adminBusy" | "adminMessage" | "setAdminHotkeys" | "setRecord" | "setSnipKeys" | "pickRecordDir" | "resetRecordDir" | "openRecordDir" | "recMessage">;

export function useAppPrefs(migrateEditorKey = false): AppPrefs {
  const [state, setState] = useState<State | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [adminBusy, setAdminBusy] = useState(false);
  const [adminMessage, setAdminMessage] = useState<string | null>(null);
  useEffect(() => {
    if (!inTauri) return;
    let active = true;
    void import("@tauri-apps/api/core").then(async ({ invoke }) => {
      let prefs = await invoke<State>("app_prefs");
      if (!active) return;
      if (migrateEditorKey) {
        const storage = "catHide.customShortcuts.v1";
        try {
          const raw = localStorage.getItem(storage);
          if (raw) {
            const keys = migrateMaskKey(prefs.snipKeys, JSON.parse(raw)?.autoDetect);
            if (keys !== prefs.snipKeys) prefs = await invoke<State>("set_snip_keys", { keys });
            localStorage.removeItem(storage);
          }
        } catch {
          // Storage can be unavailable. Keep the native mapping and retry on the next launch.
        }
      }
      if (active) setState(prefs);
    }).catch(() => undefined);
    return () => { active = false; };
  }, [migrateEditorKey]);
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
  const [recMessage, setRecMessage] = useState<string | null>(null);
  // Keep rapid arrow-key changes responsive. Only the last queued choice needs a disk write.
  const pending = useRef<RecordPrefs | null>(null);
  const saving = useRef(Promise.resolve());
  const setRecord = useCallback((change: Partial<RecordPrefs>) => {
    if (!state) return;
    const next = { ...(pending.current ?? state), ...change };
    pending.current = next;
    setState(s => s && { ...s, ...change });
    setRecMessage(null);
    saving.current = saving.current.then(async () => {
      if (pending.current !== next) return;
      try {
        const { invoke } = await import("@tauri-apps/api/core");
        const { recProfiles } = await invoke<State>("set_record_prefs", {
          quality: next.recQuality, hevc: next.recHevc, system: next.recSystem,
          mic: next.recMic, countdown: next.recCountdown, cursor: next.recCursor,
        });
        if (pending.current === next) setState(s => s && { ...s, recProfiles });
      } catch (error) {
        if (pending.current !== next) return;
        setRecMessage(typeof error === "string" ? error : "录屏设置未保存，请重试。");
        const saved = await import("@tauri-apps/api/core").then(m => m.invoke<State>("app_prefs")).catch(() => null);
        if (saved && pending.current === next) setState(saved);
      } finally {
        if (pending.current === next) pending.current = null;
      }
    });
  }, [state]);
  const setSnipKeys = useCallback((keys: number[]) => {
    setMessage(null);
    void import("@tauri-apps/api/core").then(({ invoke }) =>
      invoke<State>("set_snip_keys", { keys }).then(setState, (error) => setMessage(String(error))),
    );
  }, []);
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
    recProfiles: state?.recProfiles ?? [],
    recHevc: state?.recHevc ?? false,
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
    backgroundInstall: state?.backgroundInstall ?? false,
    version: state?.version ?? "",
    message,
    set,
  };
}

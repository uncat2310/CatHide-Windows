import { useCallback, useEffect, useState } from "react";
import { inTauri } from "./platform";

export interface Release {
  version: string;
  page: string;
  notes: string;
  exe_size: number;
  stage: { kind: "available" | "ready" | "retry" } | { kind: "fetching"; done: number };
}

interface Check {
  current: string;
  release: Release | null;
}

export type UpdateState =
  | { kind: "idle" }
  | { kind: "checking" }
  | { kind: "latest" }
  | { kind: "available"; release: Release }
  | { kind: "downloading"; release: Release; done: number; total: number }
  | { kind: "error"; message: string; release?: Release };

async function invoke<T>(cmd: string, args?: Record<string, unknown>) {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

/** 检查更新 / 立即更新 (Windows app). Starts from whatever the automatic check already found. */
export function useUpdate(focusUpdate = false, newVersion: string | null = null) {
  const [state, setState] = useState<UpdateState>({ kind: "idle" });
  useEffect(() => {
    if (!inTauri) return;
    let active = true;
    const refresh = (release: Release | null) => {
      if (active && release) {
        setState(prev => prev.kind === "checking" || prev.kind === "downloading" ? prev : { kind: "available", release });
      }
    };
    const subscription = import("@tauri-apps/api/event").then(async ({ listen }) => {
      const off = await listen<Release>("update-background", e => refresh(e.payload));
      if (active) void invoke<Check>("update_pending").then(({ release }) => refresh(release), () => undefined);
      return off;
    });
    return () => { active = false; void subscription.then(off => off()); };
  }, [focusUpdate, newVersion]);

  const check = useCallback(async () => {
    setState({ kind: "checking" });
    try {
      const c = await invoke<Check>("update_check");
      setState(c.release ? { kind: "available", release: c.release } : { kind: "latest" });
      if (c.release) {
        const current = await invoke<Check>("update_pending");
        if (current.release) setState(prev => prev.kind === "available" ? { kind: "available", release: current.release! } : prev);
      }
    } catch (e) {
      setState({ kind: "error", message: String(e) });
    }
  }, []);

  const install = useCallback(async (release: Release, confirmed: number) => {
    setState({ kind: "downloading", release, done: 0, total: release.exe_size });
    const { listen } = await import("@tauri-apps/api/event");
    const off = await listen<[number, number]>("update-progress", (e) => setState({ kind: "downloading", release, done: e.payload[0], total: e.payload[1] }));
    try {
      await invoke("update_install", { confirmed }); // restarts the app on success
    } catch (e) {
      const message = String(e);
      if (message.includes("NO_WRITE")) {
        // The exe sits where it can't be replaced (e.g. Program Files): download in the browser.
        void openPage(release.page);
        setState({ kind: "error", release, message: "猫猫藏藏所在的文件夹不能写入，已在浏览器打开下载页面，下载后替换原来的 exe 即可。" });
      } else {
        setState({ kind: "error", release, message });
      }
    } finally {
      off();
    }
  }, []);

  return { state, check, install };
}

export function openPage(url: string) {
  return invoke("open_release_page", { url }).catch(() => undefined);
}

export function sizeMB(bytes: number) {
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

import { useCallback, useEffect, useState } from "react";
import { inTauri } from "./platform";

// 增强识别: PaddleOCR (handwriting and hard text) as an optional download, see paddle.rs.

const KEY = "catHide.enhancedOcr";

export interface EnhancedOcr {
  /** Can be used here (the Windows build). */
  available: boolean;
  installed: boolean;
  /** On, and installed: 自动识别 also runs PaddleOCR. */
  enabled: boolean;
  /** Download size in bytes. */
  size: number;
  /** [done, total] bytes while downloading. */
  progress: [number, number] | null;
  /** Last problem (download failed, removal waits for a restart…). */
  message: string | null;
  setEnabled: (on: boolean) => void;
  remove: () => void;
}

export function useEnhancedOcr(): EnhancedOcr {
  const [installed, setInstalled] = useState(false);
  const [size, setSize] = useState(0);
  const [wanted, setWanted] = useState(() => {
    try {
      return localStorage.getItem(KEY) === "true";
    } catch {
      return false;
    }
  });
  const [progress, setProgress] = useState<[number, number] | null>(null);
  const [message, setMessage] = useState<string | null>(null);

  const store = (on: boolean) => {
    setWanted(on);
    try {
      localStorage.setItem(KEY, String(on));
    } catch {
      /* this session only */
    }
  };

  useEffect(() => {
    if (!inTauri) return;
    void import("@tauri-apps/api/core").then(async ({ invoke }) => {
      const s = await invoke<{ installed: boolean; size: number }>("enhanced_ocr_status");
      setInstalled(s.installed);
      setSize(s.size);
    });
  }, []);

  const setEnabled = useCallback(
    async (on: boolean) => {
      setMessage(null);
      if (!on || installed) return store(on);
      if (progress) return;
      const [{ invoke }, { listen }] = await Promise.all([import("@tauri-apps/api/core"), import("@tauri-apps/api/event")]);
      setProgress([0, size]);
      const stop = await listen<[number, number]>("enhanced-progress", (e) => setProgress(e.payload));
      try {
        await invoke("enhanced_ocr_install");
        setInstalled(true);
        store(true);
      } catch (err) {
        setMessage(String(err));
        store(false);
      } finally {
        stop();
        setProgress(null);
      }
    },
    [installed, progress, size],
  );

  const remove = useCallback(async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    try {
      const later = await invoke<boolean>("enhanced_ocr_remove");
      setInstalled(false);
      store(false);
      setMessage(later ? "组件已停用，重新打开软件后会删除剩余文件" : null);
    } catch (err) {
      setMessage(String(err));
    }
  }, []);

  return {
    available: inTauri,
    installed,
    enabled: wanted && installed,
    size,
    progress,
    message,
    setEnabled: (on) => void setEnabled(on),
    remove: () => void remove(),
  };
}

export const formatMB = (bytes: number) => `${(bytes / 1048576).toFixed(bytes < 10485760 ? 1 : 0)} MB`;

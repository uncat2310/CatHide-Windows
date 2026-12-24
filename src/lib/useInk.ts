import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import { clampBrush, clampInk, DEFAULT_BRUSH, DEFAULT_ERASER, inkPixels, type Tool } from "./model";
import { inTauri } from "./platform";

interface Settings {
  pen: number | null;
  arrow: number | null;
  mask: number | null;
  eraser: number | null;
  curved: boolean;
}

function initialSettings(): Settings {
  const empty = { pen: null, arrow: null, mask: null, eraser: null, curved: false };
  if (inTauri) return empty;
  try {
    const saved = JSON.parse(localStorage.getItem("catHide.ink") || "{}");
    return { pen: Number.isInteger(saved.pen) ? clampInk(saved.pen) : null,
      mask: Number.isInteger(saved.mask) ? clampBrush(saved.mask) : null,
      eraser: Number.isInteger(saved.eraser) ? clampBrush(saved.eraser) : null,
      arrow: Number.isInteger(saved.arrow) ? clampInk(saved.arrow) : null, curved: saved.curved === true };
  } catch { return empty; }
}

/** The native overlay can run while the editor is hidden. Subscribe before
 * reading its current widths so an intervening capture can't be missed. */
export function useInk(tool: Tool, width = 1000, height = 1000) {
  const [settings, setSettings] = useState(initialSettings);
  const [legacy] = useState(() => {
    try { return localStorage.getItem("catHide.inkWidth"); } catch { return null; }
  });
  const saveTimer = useRef(0);
  const version = useRef(0);
  const flush = useCallback(() => {
    if (!saveTimer.current) return;
    clearTimeout(saveTimer.current);
    saveTimer.current = 0;
    void invoke("set_ink", { persist: true }).catch(() => {});
  }, []);

  useEffect(() => {
    if (!inTauri) {
      try { localStorage.setItem("catHide.ink", JSON.stringify(settings)); } catch { /* session only */ }
    }
  }, [settings]);

  useEffect(() => {
    if (!inTauri) return;
    let disposed = false;
    let unsub: (() => void) | undefined;
    const startVersion = version.current;
    void import("@tauri-apps/api/event").then(async ({ listen }) => {
      const stop = await listen<Settings>("ink-changed", ({ payload }) => {
        version.current++;
        setSettings(payload);
      });
      if (disposed) { stop(); return; }
      unsub = stop;
      const ready = await invoke<Settings>("get_ink");
      if (!disposed && version.current === startVersion) setSettings(ready);
    }).catch(() => {});
    window.addEventListener("pagehide", flush);
    return () => {
      disposed = true;
      unsub?.();
      window.removeEventListener("pagehide", flush);
      flush();
    };
  }, [flush]);

  const change = useCallback((patch: Partial<Settings>) => {
    version.current++;
    setSettings((prev) => ({ ...prev, ...patch }));
    if (!inTauri) return;
    void invoke("set_ink", { ...patch, persist: false }).catch(() => {});
    clearTimeout(saveTimer.current);
    saveTimer.current = window.setTimeout(flush, 180);
  }, [flush]);
  const widthFor = (t: Tool) => {
    if (t === "mosaic" || t === "rectangle") return settings.mask ?? DEFAULT_BRUSH;
    if (t === "eraser") return settings.eraser ?? DEFAULT_ERASER;
    return settings[t] ?? inkPixels(legacy, width, height, t);
  };
  const key = tool === "rectangle" || tool === "mosaic" ? "mask" : tool;
  const selected = settings[key];
  const setInkWidth = useCallback((px: number) => {
    const width = key === "mask" || key === "eraser" ? clampBrush(px) : clampInk(px);
    if (width !== selected) change({ [key]: width });
  }, [change, key, selected]);
  const setCurved = useCallback((curved: boolean) => {
    if (curved !== settings.curved) change({ curved });
  }, [change, settings.curved]);
  return { inkWidth: widthFor(tool), widthFor, setInkWidth, curved: settings.curved, setCurved };
}

import { useCallback, useEffect, useState } from "react";
import { inTauri } from "./platform";

/** One translation: the recognised text and its translation. */
export interface Translated {
  original: string;
  text: string;
  /** "英语" / "简体中文". */
  target: string;
  provider: string;
}

export interface TranslateConfig {
  provider: "bilibili" | "custom";
  baseUrl: string;
  model: string;
  hasKey: boolean;
}

async function invoke<T>(cmd: string, args?: unknown, options?: { headers: Record<string, string> }) {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args as Record<string, unknown>, options);
}

/** Reads the text in an RGBA picture (Windows OCR, on this computer) and translates it, or with
 * `onlyText` just returns what was read (识别文字, nothing leaves the computer). */
export function translatePixels(rgba: Uint8Array, width: number, height: number, onlyText = false) {
  return invoke<Translated>("translate_image", rgba, { headers: { "x-width": String(width), "x-height": String(height), "x-only-text": onlyText ? "1" : "0" } });
}

/** The 翻译 service settings (Windows app). */
export function useTranslateConfig() {
  const [cfg, setCfg] = useState<TranslateConfig | null>(null);
  const [note, setNote] = useState<{ ok: boolean; text: string } | null>(null);
  const [testing, setTesting] = useState(false);
  useEffect(() => {
    if (inTauri) void invoke<TranslateConfig>("translate_config").then(setCfg, () => undefined);
  }, []);
  /** `key`: undefined keeps the saved key, "" removes it. */
  const save = useCallback(async (next: Omit<TranslateConfig, "hasKey">, key?: string) => {
    setNote(null);
    try {
      setCfg(await invoke<TranslateConfig>("set_translate_config", { provider: next.provider, baseUrl: next.baseUrl, model: next.model, key: key ?? null }));
      return true;
    } catch (e) {
      setNote({ ok: false, text: String(e) });
      return false;
    }
  }, []);
  const test = useCallback(async () => {
    setTesting(true);
    setNote(null);
    try {
      const text = await invoke<string>("translate_test");
      setNote({ ok: true, text: `连接正常：${text}` });
    } catch (e) {
      setNote({ ok: false, text: String(e) });
    } finally {
      setTesting(false);
    }
  }, []);
  return { cfg, save, test, testing, note };
}

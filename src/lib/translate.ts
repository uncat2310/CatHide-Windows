import { useCallback, useEffect, useState } from "react";
import { inTauri } from "./platform";

export interface CellReview {
  row: number;
  col: number;
  original: string;
  uncertain: boolean;
}

/** One translation: the recognised text and its translation. */
export interface Translated {
  table?: string[][];
  review?: CellReview[];
  original: string;
  text: string;
  /** "英语" / "简体中文". */
  target: string;
  provider: string;
}

export type TargetLang = "zh" | "en" | "ja" | "ko";

export interface TranslateConfig {
  provider: "bilibili" | "custom";
  indexModel: "2B" | "9B" | "35B-A3B";
  baseUrl: string;
  model: string;
  target: TargetLang;
  thinking: boolean;
  hasKey: boolean;
  /** AI 识别: the picture itself goes to the custom service's model, which reads (and translates) it. */
  aiOcr: boolean;
}

/** OpenAI-compatible services: picking one fills in its address (and a model when it is certain). */
export const PRESETS: { name: string; url: string; model?: string }[] = [
  { name: "DeepSeek", url: "https://api.deepseek.com", model: "deepseek-flash" },
  { name: "通义千问（阿里云百炼）", url: "https://dashscope.aliyuncs.com/compatible-mode/v1" },
  { name: "Kimi（月之暗面）", url: "https://api.moonshot.cn/v1" },
  { name: "智谱 GLM", url: "https://open.bigmodel.cn/api/paas/v4" },
  { name: "豆包（火山方舟）", url: "https://ark.cn-beijing.volces.com/api/v3" },
  { name: "硅基流动", url: "https://api.siliconflow.cn/v1" },
  { name: "OpenAI", url: "https://api.openai.com/v1" },
  { name: "OpenRouter", url: "https://openrouter.ai/api/v1" },
  { name: "Ollama（本机）", url: "http://localhost:11434/v1" },
  { name: "LM Studio（本机）", url: "http://localhost:1234/v1" },
];

async function invoke<T>(cmd: string, args?: unknown, options?: { headers: Record<string, string> }) {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args as Record<string, unknown>, options);
}

/** Reads the text in an RGBA picture (Windows OCR, on this computer) and translates it, or with
 * `onlyText` returns the OCR result using the configured local or vision provider. */
export function translatePixels(rgba: Uint8Array, width: number, height: number, onlyText = false) {
  return invoke<Translated>("translate_image", rgba, { headers: { "x-width": String(width), "x-height": String(height), "x-only-text": onlyText ? "1" : "0" } });
}

/** 原位翻译: the picture's paragraphs, where they are and their colours, and their translations
 * (null: already in the target language). Partial results arrive as "translate-overlay-partial". */
export function translateOverlay(rgba: Uint8Array, width: number, height: number, job: number, target?: TargetLang) {
  return invoke<{ blocks: import("./inplace").Block[]; translated: (string | null)[]; target: string; provider: string }>("translate_overlay", rgba, {
    headers: { "x-width": String(width), "x-height": String(height), "x-job": String(job), "x-target": target ?? "" },
  });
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
    try {
      setCfg(await invoke<TranslateConfig>("set_translate_config", { ...next, key: key ?? null }));
      return true;
    } catch (e) {
      setNote({ ok: false, text: String(e) });
      return false;
    }
  }, []);
  const test = useCallback(async (next: Omit<TranslateConfig, "hasKey">, key: string) => {
    const { provider, baseUrl, model, thinking, aiOcr } = next;
    const vision = provider === "custom" && aiOcr;
    const draft = { provider, index_model: next.indexModel, base_url: baseUrl.trim(), model: model.trim(), thinking, ai_ocr: vision };
    setTesting(true);
    setNote(null);
    try {
      let sample = "", picture: string | null = null;
      if (vision) {
        // Only the bitmap leaves this page. The answer never goes into the prompt.
        sample = String(100000 + (crypto.getRandomValues(new Uint32Array(1))[0] % 900000));
        const canvas = document.createElement("canvas");
        canvas.width = 420;
        canvas.height = 128;
        const g = canvas.getContext("2d")!;
        g.fillStyle = "white";
        g.fillRect(0, 0, 420, 128);
        g.font = "bold 84px Consolas, monospace";
        g.textAlign = "center";
        g.fillStyle = "black";
        g.fillText(sample, 210, 92);
        picture = canvas.toDataURL("image/png");
      }
      const reply = await invoke<string>("translate_test", { draft, key: provider === "custom" ? key.trim() || null : null, picture });
      if (vision && reply.trim() !== sample) throw "未能读出测试图，请检查模型";
      setNote({ ok: true, text: vision ? "识图成功" : "连接成功" });
    } catch (e) {
      setNote({ ok: false, text: String(e) });
    } finally {
      setTesting(false);
    }
  }, []);
  const models = useCallback((baseUrl: string, key: string) => invoke<string[]>("translate_models", { baseUrl, key: key || null }), []);
  return { cfg, save, test, testing, note, setNote, models };
}

/** The languages a result can be switched to, and the codes of the names the service reports. */
export const TARGET_CHIPS: { id: TargetLang; label: string }[] = [
  { id: "zh", label: "中" },
  { id: "en", label: "英" },
  { id: "ja", label: "日" },
  { id: "ko", label: "韩" },
];
/** "英语" / "日语" / "韩语" / "简体中文", or already a code ("en"…), as a language code. */
export const codeOfTarget = (name?: string): TargetLang =>
  name === "英语" || name === "en" ? "en" : name === "日语" || name === "ja" ? "ja" : name === "韩语" || name === "ko" ? "ko" : "zh";

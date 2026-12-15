import { invoke } from "@tauri-apps/api/core";
import type { MaskCompositor } from "../engine/mask";
import type { ImageItem } from "./images";
import { inTauri } from "./platform";
import { suggestions, type Detection, type Suggestion } from "./sensitive";

declare global {
  interface Window {
    /** Dev builds in a browser: stand-in for the Windows OCR command. */
    __cathideDetect?: (w: number, h: number) => Promise<Detection>;
  }
}

export const canDetect = inTauri || import.meta.env.DEV;

/**
 * Read the image (unmasked, at texture size) using both local OCR engines.
 */
export async function findSensitive(c: MaskCompositor, item: ImageItem & { tex: WebGLTexture }): Promise<{ list: Suggestion[]; warning: string | null }> {
  const w = item.texWidth;
  const h = item.texHeight;
  let found: Detection;
  if (inTauri) {
    const px = c.renderFull(item, []);
    found = await invoke<Detection>("detect_image", px, { headers: { "x-width": String(w), "x-height": String(h) } });
    if (!found.language && !found.lines.length && !found.codes.length) throw new Error("这台电脑没有可用的文字识别语言，请在 Windows 设置 → 时间和语言 → 语言中添加中文或英文");
  } else if (import.meta.env.DEV && window.__cathideDetect) found = await window.__cathideDetect(w, h);
  else throw new Error("自动识别需要在 Windows 版中使用");
  const list = suggestions(found);
  return { list, warning: found.enhanced_error ? `增强识别没有运行：${found.enhanced_error}` : null };
}

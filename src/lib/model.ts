// Names, labels and limits mirror MosaicCore/MosaicModels.swift and MosaicDocumentState.swift.

export type Tool = "mosaic" | "rectangle" | "eraser" | "pen" | "arrow";
export type Effect = "mosaic" | "blur" | "solid";
export type Granularity = "fine" | "medium" | "coarse";
export type ThemeMode = "system" | "light" | "dark";

export const TOOL_TITLE: Record<Tool, string> = { mosaic: "涂抹", rectangle: "框选", eraser: "橡皮", pen: "画笔", arrow: "箭头" };

/** Pen and arrow draw ink on top of the picture; the others paint or remove masking. */
export const isInkTool = (t: Tool) => t === "pen" || t === "arrow";

/** A few everyday ink colours for the pen and arrow (InkColor in MosaicModels.swift). */
export type InkColor = "red" | "yellow" | "green" | "blue" | "black" | "white" | `#${string}`;
export const INK_COLORS: { id: InkColor; title: string; rgb: [number, number, number] }[] = [
  { id: "red", title: "红", rgb: [1.0, 0.23, 0.19] },
  { id: "yellow", title: "黄", rgb: [1.0, 0.8, 0.0] },
  { id: "green", title: "绿", rgb: [0.2, 0.78, 0.35] },
  { id: "blue", title: "蓝", rgb: [0.0, 0.48, 1.0] },
  { id: "black", title: "黑", rgb: [0.11, 0.11, 0.12] },
  { id: "white", title: "白", rgb: [1.0, 1.0, 1.0] },
];
export function inkRgb(c: InkColor | undefined): [number, number, number] {
  if (c?.startsWith("#") && /^#[0-9a-f]{6}$/i.test(c)) {
    const n = parseInt(c.slice(1), 16);
    return [(n >> 16) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255];
  }
  return (INK_COLORS.find(x => x.id === c) ?? INK_COLORS[0]).rgb;
}

export const INK_PRESETS = [1, 2, 3, 5, 8] as const;
export const MIN_INK = 1, MAX_INK = 32;
export const clampInk = (n: number) => Math.max(MIN_INK, Math.min(MAX_INK, Math.round(n)));

/** Only applies until a tool's first explicit pixel setting. */
export function inkPixels(legacy: string | null, w: number, h: number, tool: "pen" | "arrow") {
  const m = Math.max(w, h) > 2.5 * Math.min(w, h) ? Math.min(w, h) : Math.max(w, h);
  if (legacy === "thin") return clampInk(Math.max(3, m / 400));
  if (legacy === "medium") return clampInk(Math.max(4, m / 220));
  if (legacy === "thick") return clampInk(Math.max(6, m / 120));
  return tool === "arrow" ? 2 : 3;
}
export const EFFECT_TITLE: Record<Effect, string> = { mosaic: "马赛克", blur: "高斯模糊", solid: "纯色遮挡" };
export const EFFECT_SHORT: Record<Effect, string> = { mosaic: "马赛克", blur: "模糊", solid: "纯色" };

export function granularityTitle(g: Granularity, effect: Effect) {
  if (effect === "solid") return { fine: "黑", medium: "灰", coarse: "白" }[g];
  return { fine: "小", medium: "中", coarse: "大" }[g];
}

export const THEME_TITLE: Record<ThemeMode, string> = { system: "跟随系统", light: "白天模式", dark: "黑夜模式" };
export const THEME_NEXT: Record<ThemeMode, ThemeMode> = { system: "light", light: "dark", dark: "system" };

export const MIN_BRUSH = 1;
export const MAX_BRUSH = 120;
export const DEFAULT_BRUSH = 32;
export const DEFAULT_ERASER = 16;
export const ERASER_PRESETS = [4, 8, 16, 32, 64] as const;
export const clampBrush = (n: number) => Math.max(MIN_BRUSH, Math.min(MAX_BRUSH, Math.round(n)));

// ~128 MiB of mipmapped RGBA source textures. Never reduce the active image to
// make room for speculative loads. Only keep the previous page if already loaded.
export function residentImages(
  pages: readonly { id: string; texWidth: number; texHeight: number; tex: unknown }[], current: number,
) {
  const keep = new Set<string>();
  let budget = 24 * 1024 * 1024;
  if (!pages[current]) return keep;
  for (const i of [current, current + 1, current - 1]) {
    const p = pages[i];
    if (!p || (i < current && !p.tex)) continue;
    const pixels = p.texWidth * p.texHeight;
    if (i !== current && pixels > budget) continue;
    keep.add(p.id);
    budget -= pixels;
  }
  return keep;
}

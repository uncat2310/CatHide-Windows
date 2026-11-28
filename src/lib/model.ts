// Names, labels and limits mirror MosaicCore/MosaicModels.swift and MosaicDocumentState.swift.

export type Tool = "mosaic" | "rectangle" | "eraser";
export type Effect = "mosaic" | "blur" | "solid";
export type Granularity = "fine" | "medium" | "coarse";
export type ThemeMode = "system" | "light" | "dark";

export const TOOL_TITLE: Record<Tool, string> = { mosaic: "涂抹", rectangle: "框选", eraser: "橡皮" };
export const EFFECT_TITLE: Record<Effect, string> = { mosaic: "马赛克", blur: "高斯模糊", solid: "纯色遮挡" };
export const EFFECT_SHORT: Record<Effect, string> = { mosaic: "马赛克", blur: "模糊", solid: "纯色" };

export function granularityTitle(g: Granularity, effect: Effect) {
  if (effect === "solid") return { fine: "黑", medium: "灰", coarse: "白" }[g];
  return { fine: "小", medium: "中", coarse: "大" }[g];
}

export const THEME_TITLE: Record<ThemeMode, string> = { system: "跟随系统", light: "白天模式", dark: "黑夜模式" };
export const THEME_NEXT: Record<ThemeMode, ThemeMode> = { system: "light", light: "dark", dark: "system" };

export const MIN_BRUSH = 8;
export const MAX_BRUSH = 120;
export const DEFAULT_BRUSH = 36;
export const BRUSH_STEP = 4;

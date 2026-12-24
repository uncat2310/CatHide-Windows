import { Slider } from "glisse";
import { ArrowUpRight, Droplet, Eraser, Grid3x3, Paintbrush, Pencil, Square, SquareDashed } from "lucide-react";
import { useState } from "react";
import {
  EFFECT_TITLE,
  ERASER_PRESETS,
  granularityTitle,
  INK_COLORS,
  isInkTool,
  MAX_BRUSH,
  MIN_BRUSH,
  TOOL_TITLE,
  type Effect,
  type Granularity,
  type InkColor,
  type Tool,
} from "../lib/model";
import { InkControls } from "./InkControls";
import { Divider, Glass } from "./Glass";
import { SegmentedControl, type SegmentOption } from "./SegmentedControl";
import { ZoomScrub } from "./ZoomScrub";

const TOOL_ICON = { mosaic: Paintbrush, rectangle: SquareDashed, eraser: Eraser, pen: Pencil, arrow: ArrowUpRight } as const;
const TOOL_OPTIONS: readonly SegmentOption<Tool>[] = (Object.keys(TOOL_ICON) as Tool[]).map((t) => {
  const Icon = TOOL_ICON[t];
  return {
    value: t,
    label: (
      <span className="lbl">
        <Icon size={11} strokeWidth={2.3} />
        {TOOL_TITLE[t]}
      </span>
    ),
  };
});

const GRANULARITY: Granularity[] = ["fine", "medium", "coarse"];
const GRANULARITY_OPTIONS: Record<"solid" | "other", readonly SegmentOption<Granularity>[]> = {
  solid: GRANULARITY.map((g) => ({ value: g, label: granularityTitle(g, "solid") })),
  other: GRANULARITY.map((g) => ({ value: g, label: granularityTitle(g, "mosaic") })),
};

const EFFECT_ICON = { mosaic: Grid3x3, blur: Droplet, solid: Square } as const;
/** 马赛克 / 模糊 / 纯色 as icons (the names are in their tips), side by side as the strengths are. */
const EFFECT_OPTIONS: readonly SegmentOption<Effect>[] = (["mosaic", "blur", "solid"] as Effect[]).map((e) => {
  const Icon = EFFECT_ICON[e];
  return {
    value: e,
    label: (
      <span className="lbl" data-tip={EFFECT_TITLE[e]} aria-label={EFFECT_TITLE[e]}>
        <Icon size={12} strokeWidth={2.3} fill={e === "solid" ? "currentColor" : "none"} />
      </span>
    ),
  };
});

interface Props {
  tool: Tool;
  effect: Effect;
  granularity: Granularity;
  inkColor: InkColor;
  widthFor: (tool: Tool) => number;
  curved: boolean;
  onCurved: (curved: boolean) => void;
  onTool: (t: Tool) => void;
  onInkColor: (c: InkColor) => void;
  onInkWidth: (px: number) => void;
  onEffect: (e: Effect) => void;
  onGranularity: (g: Granularity) => void;
}

/**
 * The floating glass capsule above the filmstrip: tool, then brush, style and strength — or, for
 * 画笔 / 箭头, colour and line width — and zoom.
 */
export function ControlPill(p: Props) {
  const [preview, setPreview] = useState<Tool | null>(null);
  const tool = preview ?? p.tool;
  const ink = isInkTool(tool), width = p.widthFor(tool);
  return (
    <Glass className="pill" role="toolbar" aria-label="打码工具">
      <SegmentedControl options={TOOL_OPTIONS} value={p.tool} onChange={p.onTool} onPreview={setPreview} ariaLabel="工具" segment={58} />
      <Divider />
      {/* Both sets stay mounted in one grid cell and cross-fade, so the capsule keeps its width
          and nothing under the pointer jumps while the tool switcher is being dragged. */}
      <div className="swap" data-tool={tool} inert={preview !== null}>
        <div className={ink ? "swap-pane" : "swap-pane on"} aria-hidden={ink} inert={ink}>
          <BrushSize key={tool} size={width} eraser={tool === "eraser"} disabled={tool === "rectangle"} onChange={p.onInkWidth} />
          <Divider />
          {tool === "eraser" ? (
            <div className="ink-controls eraser" role="group" aria-label="橡皮擦粗细">
              {ERASER_PRESETS.map((px, i) => (
                <button key={px} aria-label={px + " 像素"} data-tip={px + " px"} aria-pressed={px === width}
                  onClick={() => p.onInkWidth(px)}>
                  <span aria-hidden="true" style={{ width: 5 + 3 * i, height: 5 + 3 * i }} />
                </button>
              ))}
            </div>
          ) : <EffectControls {...p} />}
        </div>
        <div className={ink ? "swap-pane on" : "swap-pane"} aria-hidden={!ink} inert={!ink} role="group" aria-label="标注样式">
          <div className="swatches" data-tip="颜色">
            {p.inkColor.startsWith("#") && <span className="swatch on" style={{ "--c": p.inkColor } as React.CSSProperties} data-tip={p.inkColor} aria-label={p.inkColor} />}
            {INK_COLORS.map((c) => (
              <button
                key={c.id}
                className={c.id === p.inkColor ? "swatch on" : "swatch"}
                style={{ "--c": `rgb(${c.rgb.map((v) => Math.round(v * 255)).join(",")})` } as React.CSSProperties}
                onClick={() => p.onInkColor(c.id)}
                aria-label={c.title}
                aria-pressed={c.id === p.inkColor}
                data-tip={c.title}
              />
            ))}
          </div>
          <Divider />
          <InkControls arrow={tool === "arrow"} inkWidth={ink ? width : 1} curved={p.curved}
            onInkWidth={p.onInkWidth} onCurved={p.onCurved} />
        </div>
      </div>
      <Divider />
      <ZoomScrub />
    </Glass>
  );
}

function EffectControls(p: Props) {
  return (
    <div className="fx">
      <SegmentedControl options={EFFECT_OPTIONS} value={p.effect} onChange={p.onEffect} ariaLabel="打码样式" title="打码样式（马赛克 / 高斯模糊 / 纯色遮挡）" segment={34} />
      <SegmentedControl
        options={GRANULARITY_OPTIONS[p.effect === "solid" ? "solid" : "other"]}
        value={p.granularity}
        onChange={p.onGranularity}
        ariaLabel={p.effect === "solid" ? "纯色预设" : "打码强度"}
        title={p.effect === "solid" ? "纯色预设（黑 / 灰 / 白）" : "打码强度（小 / 中 / 大）"}
        segment={34}
      />
    </div>
  );
}

function BrushSize({ size, eraser, disabled, onChange }: { size: number; eraser: boolean; disabled: boolean; onChange: (n: number) => void }) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState("");
  const ratio = (size - MIN_BRUSH) / (MAX_BRUSH - MIN_BRUSH);
  const commit = () => {
    const n = Math.round(Number(draft));
    if (Number.isFinite(n) && draft.trim()) onChange(Math.min(MAX_BRUSH, Math.max(MIN_BRUSH, n)));
    setEditing(false);
  };
  const dot = 6 + ratio * 11;
  return (
    <div className={disabled ? "brush disabled" : "brush"} aria-disabled={disabled}>
      <span className="brush-label">{eraser ? "橡皮" : "笔刷"}</span>
      <span className="brush-dot-box" aria-hidden="true">
        <span className={eraser ? "brush-dot eraser" : "brush-dot"} style={{ width: dot, height: dot }} />
      </span>
      <Slider
        className="brush-slider"
        min={MIN_BRUSH}
        max={MAX_BRUSH}
        value={size}
        onValueChange={onChange}
        disabled={disabled}
        aria-label={eraser ? "橡皮擦大小" : "笔刷大小"}
        data-tip="笔刷大小 · [ / ]"
      />
      {editing ? (
        <input
          className="brush-input"
          autoFocus
          inputMode="numeric"
          value={draft}
          onChange={(e) => setDraft(e.target.value.replace(/[^\d]/g, ""))}
          onKeyDown={(e) => {
            if (e.key === "Enter") commit();
            if (e.key === "Escape") setEditing(false);
          }}
          onBlur={commit}
          aria-label={`笔刷像素大小（${MIN_BRUSH}–${MAX_BRUSH}）`}
        />
      ) : (
        <button
          className="brush-value"
          disabled={disabled}
          aria-label={(eraser ? "橡皮擦" : "笔刷") + "大小 " + size + " 像素"}
          onClick={() => {
            setDraft(String(size));
            setEditing(true);
          }}
          data-tip={`点击输入精确像素（${MIN_BRUSH}–${MAX_BRUSH}）`}
        >
          {size}
        </button>
      )}
    </div>
  );
}

import { Eraser as EraserIcon, Paintbrush as PaintbrushIcon, SquareDashed as SquareDashedIcon, ZoomIn as ZoomInIcon, ZoomOut as ZoomOutIcon } from "lucide";
import { Check, ChevronDown, Droplet, Grid3x3, Square } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { Slider } from "../controls/slider";
import { ZoomScrub } from "../controls/zoomScrub";
import { useEngine } from "../engine/EngineContext";
import {
  EFFECT_SHORT,
  EFFECT_TITLE,
  granularityTitle,
  MAX_BRUSH,
  MIN_BRUSH,
  TOOL_TITLE,
  type Effect,
  type Granularity,
  type Tool,
} from "../lib/model";
import { Divider, Glass } from "./Glass";
import { iconHtml } from "./iconHtml";
import { SegmentedControl, type SegmentOption } from "./SegmentedControl";
import { Menu } from "./TitleBar";

const TOOL_OPTIONS: readonly SegmentOption<Tool>[] = [
  { value: "mosaic", html: `<span class="lbl">${iconHtml(PaintbrushIcon, 11, 2.2)}${TOOL_TITLE.mosaic}</span>` },
  { value: "rectangle", html: `<span class="lbl">${iconHtml(SquareDashedIcon, 11, 2.2)}${TOOL_TITLE.rectangle}</span>` },
  { value: "eraser", html: `<span class="lbl">${iconHtml(EraserIcon, 11, 2.2)}${TOOL_TITLE.eraser}</span>` },
];

const GRANULARITY: Granularity[] = ["fine", "medium", "coarse"];
const GRANULARITY_OPTIONS: Record<"solid" | "other", readonly SegmentOption<Granularity>[]> = {
  solid: GRANULARITY.map((g) => ({ value: g, html: granularityTitle(g, "solid") })),
  other: GRANULARITY.map((g) => ({ value: g, html: granularityTitle(g, "mosaic") })),
};

const EFFECT_ICON = { mosaic: Grid3x3, blur: Droplet, solid: Square } as const;

interface Props {
  tool: Tool;
  effect: Effect;
  granularity: Granularity;
  brushSize: number;
  onTool: (t: Tool) => void;
  onEffect: (e: Effect) => void;
  onGranularity: (g: Granularity) => void;
  onBrushSize: (n: number) => void;
  onZoomScrubbing: (active: boolean) => void;
}

/** The floating glass capsule above the filmstrip: tool, brush, style, strength and zoom. */
export function ControlPill(p: Props) {
  return (
    <Glass className="pill" role="toolbar" aria-label="打码工具">
      <SegmentedControl options={TOOL_OPTIONS} value={p.tool} onChange={p.onTool} ariaLabel="工具" width={170} />
      <Divider />
      <BrushSize size={p.brushSize} eraser={p.tool === "eraser"} disabled={p.tool === "rectangle"} onChange={p.onBrushSize} />
      <Divider />
      <div className="fx">
        <EffectMenu effect={p.effect} onChange={p.onEffect} />
        <SegmentedControl
          options={GRANULARITY_OPTIONS[p.effect === "solid" ? "solid" : "other"]}
          value={p.granularity}
          onChange={p.onGranularity}
          ariaLabel={p.effect === "solid" ? "纯色预设" : "打码强度"}
          title={p.effect === "solid" ? "纯色预设（黑 / 灰 / 白）" : "打码强度（小 / 中 / 大）"}
          width={86}
        />
      </div>
      <Divider />
      <ZoomScrubControl onActive={p.onZoomScrubbing} />
    </Glass>
  );
}

function BrushSize({ size, eraser, disabled, onChange }: { size: number; eraser: boolean; disabled: boolean; onChange: (n: number) => void }) {
  const engine = useEngine();
  const el = useRef<HTMLDivElement>(null);
  const slider = useRef<Slider | null>(null);
  const cb = useRef(onChange);
  cb.current = onChange;
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState("");
  const ratio = (size - MIN_BRUSH) / (MAX_BRUSH - MIN_BRUSH);

  useEffect(() => {
    const s = new Slider(engine, el.current!, ratio, (v) => cb.current(Math.round(MIN_BRUSH + v * (MAX_BRUSH - MIN_BRUSH))));
    slider.current = s;
    return () => s.destroy();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [engine]);
  useEffect(() => {
    if (!slider.current?.dragging) slider.current?.set(ratio);
  }, [ratio]);

  const commit = () => {
    const n = Math.round(Number(draft));
    if (Number.isFinite(n) && draft.trim()) onChange(Math.min(MAX_BRUSH, Math.max(MIN_BRUSH, n)));
    setEditing(false);
  };
  const dot = 6 + ratio * 11;
  return (
    <div className={disabled ? "brush disabled" : "brush"} aria-disabled={disabled}>
      <span className="brush-label">笔刷</span>
      <span className="brush-dot-box" aria-hidden="true">
        <span className={eraser ? "brush-dot eraser" : "brush-dot"} style={{ width: dot, height: dot }} />
      </span>
      <div ref={el} className="brush-slider" data-tip="拖动无极调节笔刷大小（[ / ] 快捷键）" aria-label="笔刷大小" />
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

function EffectMenu({ effect, onChange }: { effect: Effect; onChange: (e: Effect) => void }) {
  const [open, setOpen] = useState(false);
  const Icon = EFFECT_ICON[effect];
  return (
    <div className="menu-anchor">
      <button
        className="fx-btn"
        onClick={() => setOpen((v) => !v)}
        data-tip="切换打码样式（马赛克 / 高斯模糊 / 纯色遮挡）"
        aria-haspopup="menu"
        aria-expanded={open}
      >
        <Icon size={11} strokeWidth={2.4} fill={effect === "solid" ? "currentColor" : "none"} />
        <span>{EFFECT_SHORT[effect]}</span>
        <ChevronDown size={10} strokeWidth={2.6} className="chev" />
      </button>
      {open && (
        <Menu onClose={() => setOpen(false)} align="center" up>
          {(Object.keys(EFFECT_TITLE) as Effect[]).map((e) => {
            const I = EFFECT_ICON[e];
            return (
              <button
                key={e}
                role="menuitemradio"
                aria-checked={e === effect}
                onClick={() => {
                  setOpen(false);
                  onChange(e);
                }}
              >
                <I size={13} strokeWidth={2} fill={e === "solid" ? "currentColor" : "none"} />
                <span>{EFFECT_TITLE[e]}</span>
                {e === effect && <Check size={13} strokeWidth={2.4} className="check" />}
              </button>
            );
          })}
        </Menu>
      )}
    </div>
  );
}

function ZoomScrubControl({ onActive }: { onActive: (a: boolean) => void }) {
  const engine = useEngine();
  const el = useRef<HTMLDivElement>(null);
  const cb = useRef(onActive);
  cb.current = onActive;
  const icons = useMemo(() => ({ minus: iconHtml(ZoomOutIcon, 13, 2.1), plus: iconHtml(ZoomInIcon, 13, 2.1) }), []);
  useEffect(() => {
    const z = new ZoomScrub(engine, el.current!, icons, (a) => cb.current(a));
    return () => z.destroy();
  }, [engine, icons]);
  return <div ref={el} />;
}

import { Check } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useEngine } from "../engine/EngineContext";
import type { MaskCompositor } from "../engine/mask";
import type { View } from "../engine/types";
import { rotatedSize } from "../lib/crop";
import type { ImageItem } from "../lib/images";
import { EFFECT_SHORT, type Effect, type Granularity } from "../lib/model";
import { KIND_ORDER, KIND_TITLE, suggestionStroke, type Kind, type Suggestion } from "../lib/sensitive";
import { Divider, Glass } from "./Glass";
import { SegmentedControl, type SegmentOption } from "./SegmentedControl";

export interface SuggestState {
  itemId: string;
  list: Suggestion[];
  /** Suggestions the user switched off (everything starts selected). */
  off: Set<number>;
}

type Toggle = (ids: number[], on: boolean) => void;

/**
 * Boxes over what 自动识别 found. Selected boxes already show the chosen effect on the image
 * (a preview; nothing is committed until 应用); click a box to keep that spot as it is.
 */
export function SuggestionLayer(p: { state: SuggestState; item: ImageItem; effect: Effect; granularity: Granularity; compositorRef: React.MutableRefObject<MaskCompositor | null>; onToggle: Toggle }) {
  const engine = useEngine();
  const [view, setView] = useState<View>(engine.view);
  useEffect(() => engine.onView((v) => setView({ ...v })), [engine]);

  // Live preview: the committed strokes plus the selected suggestions.
  const committed = useRef(p.item.strokes);
  committed.current = p.item.strokes;
  useLayoutEffect(() => {
    const c = p.compositorRef.current;
    if (!c) return;
    const group = -1;
    const preview = p.state.list.filter((s) => !p.state.off.has(s.id)).map((s) => suggestionStroke(s, p.item, p.effect, p.granularity, group));
    c.renderAll([...p.item.strokes, ...preview]);
    engine.setSceneTexture(c.display!);
  }, [engine, p.compositorRef, p.item, p.state, p.effect, p.granularity]);
  useLayoutEffect(
    () => () => {
      const c = p.compositorRef.current;
      if (!c) return;
      c.renderAll(committed.current);
      engine.setSceneTexture(c.display!);
    },
    [engine, p.compositorRef],
  );

  const [rw, rh] = rotatedSize(p.item.texWidth, p.item.texHeight, p.item.rotation);
  const clip = { x0: view.x, y0: view.y, x1: view.x + p.item.crop.w * rw * view.zoom, y1: view.y + p.item.crop.h * rh * view.zoom };

  return (
    <div className="sg-layer">
      {p.state.list.map((s) => {
        const a = engine.imageToView(s.rect.x, s.rect.y);
        const b = engine.imageToView(s.rect.x + s.rect.w, s.rect.y + s.rect.h);
        const x0 = Math.max(clip.x0, Math.min(a.x, b.x)) - 3;
        const y0 = Math.max(clip.y0, Math.min(a.y, b.y)) - 3;
        const x1 = Math.min(clip.x1, Math.max(a.x, b.x)) + 3;
        const y1 = Math.min(clip.y1, Math.max(a.y, b.y)) + 3;
        if (x1 - x0 < 8 || y1 - y0 < 8) return null; // cropped away
        const on = !p.state.off.has(s.id);
        // Too small for its label: just the tick (the tooltip still names the kind).
        const compact = x1 - x0 < 64 || y1 - y0 < 16;
        const kind = s.kind === "code" ? s.text : KIND_TITLE[s.kind];
        return (
          <button
            key={s.id}
            className={on ? "sg-box" : "sg-box off"}
            style={{ left: x0, top: y0, width: x1 - x0, height: y1 - y0 }}
            onClick={() => p.onToggle([s.id], !on)}
            aria-pressed={on}
            aria-label={`${KIND_TITLE[s.kind]}${s.text ? `：${s.text}` : ""}，${on ? "将会打码，点击取消" : "不打码，点击选中"}`}
            data-tip={`${kind}：${on ? "点击不打码这一处" : "点击打码这一处"}`}
          >
            <span className={compact ? "sg-tag compact" : "sg-tag"}>
              {on && <Check size={10} strokeWidth={3} />}
              {!compact && kind}
            </span>
          </button>
        );
      })}
    </div>
  );
}

const EFFECTS: readonly SegmentOption<Effect>[] = (["blur", "mosaic", "solid"] as Effect[]).map((e) => ({ value: e, label: EFFECT_SHORT[e] }));

/** Bottom bar while suggestions are shown: per-kind switches, the effect, cancel / apply. */
export function SuggestPill(p: {
  state: SuggestState;
  effect: Effect;
  onEffect: (e: Effect) => void;
  onToggle: Toggle;
  onCancel: () => void;
  onApply: () => void;
  /** Pages of the PDF this page belongs to (0: an image). */
  docPages: number;
  wholeDoc: boolean;
  onWholeDoc: (on: boolean) => void;
}) {
  const all = p.docPages > 1 && p.wholeDoc;
  const { list, off } = p.state;
  const picked = list.length - list.filter((s) => off.has(s.id)).length;
  const kinds = KIND_ORDER.filter((k) => list.some((s) => s.kind === k));
  const ids = (k: Kind) => list.filter((s) => s.kind === k).map((s) => s.id);

  return (
    <Glass className="pill suggest-pill" role="toolbar" aria-label="自动识别结果">
      <span className="sg-count">识别到 {list.length} 处</span>
      <div className="sg-kinds" role="group" aria-label="按类别选择">
        {kinds.map((k) => {
          const all = ids(k);
          const on = all.filter((id) => !off.has(id)).length;
          return (
            <button key={k} className={on ? "chip on" : "chip"} onClick={() => p.onToggle(all, on === 0)} aria-pressed={on > 0} data-tip={on ? `全部不打码` : `全部打码`}>
              {KIND_TITLE[k]}
              <span className="n">{on < all.length && on > 0 ? `${on}/${all.length}` : all.length}</span>
            </button>
          );
        })}
      </div>
      {p.docPages > 1 && (
        <>
          <Divider />
          <button
            className={p.wholeDoc ? "chip whole on" : "chip whole"}
            onClick={() => p.onWholeDoc(!p.wholeDoc)}
            aria-pressed={p.wholeDoc}
            data-tip={p.wholeDoc ? `其余 ${p.docPages - 1} 页也会自动识别并打码（关掉的类别除外），之后可以逐页检查` : "只打码当前页"}
          >
            {p.wholeDoc && <Check size={12} strokeWidth={2.6} />}
            全部 {p.docPages} 页
          </button>
        </>
      )}
      <Divider />
      <SegmentedControl options={EFFECTS} value={p.effect} onChange={p.onEffect} ariaLabel="打码效果" title="打码效果" segment={50} />
      <Divider />
      <button className="pill-btn muted" onClick={p.onCancel} data-tip="取消 (Esc)">
        取消
      </button>
      <button className="pill-btn primary" onClick={p.onApply} disabled={!picked && !all} data-tip="应用 (Enter)">
        {all ? "打码全部页面" : picked ? `打码 ${picked} 处` : "未选择"}
      </button>
    </Glass>
  );
}

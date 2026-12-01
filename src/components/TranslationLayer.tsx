import { Copy, Eye, Languages, ListCollapse, X } from "lucide-react";
import { useEffect, useState } from "react";
import { useEngine } from "../engine/EngineContext";
import type { GlassShape, View } from "../engine/types";
import { outputSize } from "../lib/export";
import type { ImageItem } from "../lib/images";
import { css, FONT, type InPlace } from "../lib/inplace";
import { codeOfTarget, TARGET_CHIPS, type TargetLang } from "../lib/translate";
import { Glass } from "./Glass";

/** 原位翻译 over the image: each translation where its paragraph was, following zoom and pan. */
export function TranslationLayer({ state, item }: { state: InPlace; item: ImageItem }) {
  const engine = useEngine();
  const [view, setView] = useState<View>(engine.view);
  useEffect(() => engine.onView((v) => setView({ ...v })), [engine]);
  // The glass bars are drawn on the canvas underneath: the translations leave holes where they
  // are, so a bar is never covered (the picture shows through its glass as usual).
  const [shapes, setShapes] = useState<GlassShape[]>([]);
  useEffect(() => {
    let last = "";
    const look = () => {
      const now = engine.glassShapes();
      const key = now.map((s) => `${s.cx | 0},${s.cy | 0},${s.hw | 0},${s.hh | 0}`).join(";");
      if (key !== last) {
        last = key;
        setShapes(now);
      }
    };
    look();
    const t = window.setInterval(look, 200);
    return () => clearInterval(t);
  }, [engine]);
  const [ow, oh] = outputSize(item);
  const z = view.zoom;
  const clip = holes(shapes, view.x, view.y, ow * z, oh * z);
  const items = state.fits.flatMap((f, i) => (f ? [{ f, b: state.blocks[i], i }] : []));
  // All the cards, then all the text (as in the exported picture), so a card never covers a
  // neighbour's words.
  return (
    <div className="tl-layer" style={{ left: view.x, top: view.y, width: ow * z, height: oh * z, clipPath: clip }} aria-hidden>
      {items.map(({ f, b, i }) => (
        <div
          key={`c${i}`}
          className={b.busy ? "tl-card busy" : "tl-card"}
          style={{
            left: f.x * z,
            top: f.y * z,
            width: f.w * z,
            height: f.h * z,
            background: b.busy ? css(b.bg, 0.72) : css(b.bg),
            borderRadius: b.busy ? Math.min(f.h / 2, b.rowH * 0.18) * z : 2,
          }}
        />
      ))}
      {items.map(({ f, b, i }) => (
        <div
          key={`t${i}`}
          className="tl-text"
          style={{
            left: f.x * z + Math.max(2, b.rowH * 0.3) * z,
            top: (f.y + f.top) * z,
            color: css(b.fg),
            font: `${f.size * z}px/${f.lineH * z}px ${state.font ?? FONT}`,
          }}
        >
          {f.lines.map((l, k) => (
            <div key={k}>{l}</div>
          ))}
        </div>
      ))}
    </div>
  );
}

/** A clip-path: the layer's box with a rounded hole for each glass panel over it (even-odd). */
function holes(shapes: GlassShape[], x0: number, y0: number, w: number, h: number) {
  const over = shapes.filter((s) => s.cx + s.hw > x0 && s.cx - s.hw < x0 + w && s.cy + s.hh > y0 && s.cy - s.hh < y0 + h);
  if (!over.length) return undefined;
  const f = (n: number) => n.toFixed(1);
  let d = `M0 0H${f(w)}V${f(h)}H0Z`;
  for (const s of over) {
    const m = 1.5;
    const l = s.cx - s.hw - x0 - m, r = s.cx + s.hw - x0 + m, t = s.cy - s.hh - y0 - m, b = s.cy + s.hh - y0 + m;
    const rad = Math.min(s.radius + m, (r - l) / 2, (b - t) / 2);
    d += `M${f(l + rad)} ${f(t)}H${f(r - rad)}A${f(rad)} ${f(rad)} 0 0 1 ${f(r)} ${f(t + rad)}V${f(b - rad)}A${f(rad)} ${f(rad)} 0 0 1 ${f(r - rad)} ${f(b)}H${f(l + rad)}A${f(rad)} ${f(rad)} 0 0 1 ${f(l)} ${f(b - rad)}V${f(t + rad)}A${f(rad)} ${f(rad)} 0 0 1 ${f(l + rad)} ${f(t)}Z`;
  }
  return `path(evenodd, "${d}")`;
}

/** What 原位翻译 is doing, and what can be done with it. */
export function InPlaceBar(p: { state: InPlace; onCopy: () => void; onList: () => void; onCompare: (on: boolean) => void; onTarget: (t: TargetLang) => void; onClose: () => void }) {
  const { state } = p;
  const total = state.blocks.length;
  const done = state.translated.filter(Boolean).length;
  const title =
    state.status === "reading"
      ? "正在识别文字…"
      : state.status === "translating"
        ? total
          ? `正在翻译 ${done}/${total} 段…`
          : "正在翻译…"
        : state.status === "error"
          ? "翻译没有完成"
          : `已翻译为${state.target ?? ""}`;
  return (
    <Glass className="translate-panel inplace-bar" radius={16} frost={0.5} role="status" aria-label="原位翻译">
      <header>
        <Languages size={15} strokeWidth={2} />
        <span>{title}</span>
        {state.status === "done" && <small>{state.provider}</small>}
        <button className="icon-btn" onClick={p.onClose} aria-label="关闭译文" data-tip="关闭译文 (Esc)">
          <X size={14} strokeWidth={2} />
        </button>
      </header>
      {(state.status === "reading" || state.status === "translating") && <div className="tp-busy" aria-busy="true" />}
      {state.status === "error" && <p className="tp-error">{state.message}</p>}
      {(state.status === "done" || state.status === "error") && (
        <footer>
          <span className="tr-seg lang-chips" role="radiogroup" aria-label="译成">
            {TARGET_CHIPS.map((c) => {
              const on = state.status === "done" && codeOfTarget(state.target) === c.id;
              return (
                <button key={c.id} role="radio" aria-checked={on} className={on ? "on" : ""} onClick={() => p.onTarget(c.id)} data-tip={`译成${c.label}文`}>
                  {c.label}
                </button>
              );
            })}
          </span>
          {state.status === "done" && (
            <>
          <button
            className="btn small"
            onPointerDown={(e) => (e.currentTarget.setPointerCapture(e.pointerId), p.onCompare(true))}
            onPointerUp={() => p.onCompare(false)}
            onPointerCancel={() => p.onCompare(false)}
            data-tip="按住看原文（也可以按住 \）"
          >
            <Eye size={13} strokeWidth={2} />
            原文
          </button>
          <button className="btn small" onClick={p.onList} data-tip="原文和译文并排列出">
            <ListCollapse size={13} strokeWidth={2} />
            列表
          </button>
          <button className="btn small primary" onClick={p.onCopy}>
            <Copy size={13} strokeWidth={2} />
            复制译文
          </button>
            </>
          )}
        </footer>
      )}
    </Glass>
  );
}

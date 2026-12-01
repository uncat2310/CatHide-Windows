import { Copy, Eye, Languages, ListCollapse, X } from "lucide-react";
import { useEffect, useState } from "react";
import { useEngine } from "../engine/EngineContext";
import type { View } from "../engine/types";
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
  const [ow, oh] = outputSize(item);
  const z = view.zoom;
  const items = state.fits.flatMap((f, i) => (f ? [{ f, b: state.blocks[i], i }] : []));
  // All the cards, then all the text (as in the exported picture), so a card never covers a
  // neighbour's words.
  return (
    <div className="tl-layer" style={{ left: view.x, top: view.y, width: ow * z, height: oh * z }} aria-hidden>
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

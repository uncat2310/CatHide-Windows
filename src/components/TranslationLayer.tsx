import { Copy, Eye, Languages, ListCollapse, X } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useEngine } from "../engine/EngineContext";
import type { View } from "../engine/types";
import { outputSize } from "../lib/export";
import type { ImageItem } from "../lib/images";
import { backgrounds, css, FONT, type InPlace } from "../lib/inplace";
import { codeOfTarget, type TargetLang } from "../lib/translate";
import { LangPicker } from "./LangPicker";

/** 原位翻译 over the image: each translation where its paragraph was, following zoom and pan. */
export function TranslationLayer({ state, item }: { state: InPlace; item: ImageItem }) {
  const engine = useEngine();
  const [view, setView] = useState<View>(engine.view);
  useEffect(() => engine.onView((v) => setView({ ...v })), [engine]);
  const [ow, oh] = outputSize(item);
  const z = view.zoom * ow / (state.width || ow), zy = view.zoom * oh / (state.height || oh);
  // The GPU samples across fractional row boundaries. paper_row checked a blank
  // source pixel above and below. Cover that fringe only in the scaled preview.
  const fringe = Math.min(zy, 1 / window.devicePixelRatio);
  const { top, bottom } = engine.pageBounds;
  const clipPath = `inset(${Math.max(0, top - view.y)}px 0 ${Math.max(0, view.y + oh * view.zoom - bottom)}px 0)`;
  const items = state.fits.flatMap((f, i) => {
    if (!f || view.y + f.y * zy > innerHeight + 100 || view.y + (f.y + f.h) * zy < -100 ||
        view.x + f.x * z > innerWidth + 100 || view.x + (f.x + f.w) * z < -100) return [];
    return [{ f, b: state.blocks[i], i }];
  });
  const layers = items.flatMap(({ b, f, i }) => backgrounds(b, f).map((part, line) => ({ ...part, i: `${i}:${line}` })));
  // All the backgrounds (the picture with the text erased, or a card), then all the text (as in
  // the exported picture), so a background never covers a neighbour's words.
  return (
    <div className="tl-layer" style={{ clipPath, left: view.x, top: view.y, width: ow * view.zoom, height: oh * view.zoom }} aria-hidden>
      {layers.map(({ f, b, i }) =>
        b.patch ? (
          <img
            key={`c${i}`}
            className="tl-patch"
            src={`data:image/png;base64,${b.patch.png}`}
            alt=""
            draggable={false}
            style={{ left: b.patch.x * z, top: b.patch.y * zy, width: b.patch.w * z, height: b.patch.h * zy }}
          />
        ) : (
          <div
            key={`c${i}`}
            className={b.busy ? "tl-card busy" : "tl-card"}
            style={{
              left: f.x * z,
              top: f.y * zy - (b.paper?.length ? fringe : 0),
              width: f.w * z,
              height: f.h * zy + (b.paper?.length ? 2 * fringe : 0),
              background: b.busy ? css(b.bg, 0.72) : css(b.bg),
              borderRadius: b.paper?.length ? 0 : b.busy ? Math.min(f.h / 2, b.rowH * 0.18) * z : 2,
            }}
          />
        ),
      )}
      {items.map(({ f, b, i }) =>
        f.lines.map((l, k) => (
          <div
            key={`t${i}-${k}`}
            className="tl-text"
            style={{
              left: f.lineX[k] * z,
              top: (f.lineY[k] - f.lineH / 2) * zy,
              color: css(b.fg),
              font: `${b.bold ? "bold " : ""}${f.size * z}px/${f.lineH * zy}px ${state.font ?? FONT}`,
            }}
          >
            {l}
            {f.mode === "rows" && b.paper?.[k]?.underline && (
              <span style={{
                position: "absolute", left: 0, width: "100%", background: "currentColor",
                top: (b.paper[k].underline!.y - f.lineY[k] + f.lineH / 2) * zy,
                height: b.paper[k].underline!.h * zy,
              }} />
            )}
          </div>
        )),
      )}
    </div>
  );
}

/** What 原位翻译 is doing, and what can be done with it. */
export function InPlaceBar(p: { state: InPlace; onCopy: () => void; onList: () => void; onCompare: (on: boolean) => void; onTarget: (t: TargetLang) => void; onRetry: () => void; onClose: () => void }) {
  const { state } = p;
  const total = state.blocks.length;
  const done = state.translated.filter(Boolean).length;
  const [waiting, setWaiting] = useState(false);
  const panel = useRef<HTMLDivElement>(null);
  const offset = useRef<{ x: number; y: number } | null>(null);
  const place = (x: number, y: number) => {
    const bar = panel.current;
    if (!bar) return;
    bar.style.right = "auto";
    bar.style.left = `${Math.max(10, Math.min(innerWidth - bar.offsetWidth - 10, x))}px`;
    bar.style.top = `${Math.max(58, Math.min(innerHeight - bar.offsetHeight - 76, y))}px`;
  };
  useLayoutEffect(() => {
    const bar = panel.current!;
    const clamp = () => { if (bar.style.left) place(bar.offsetLeft, bar.offsetTop); };
    const resize = new ResizeObserver(clamp);
    resize.observe(bar);
    window.addEventListener("resize", clamp);
    return () => { resize.disconnect(); window.removeEventListener("resize", clamp); };
  }, []);
  useEffect(() => {
    setWaiting(false);
    if (state.status !== "translating" || done) return;
    const timer = window.setTimeout(() => setWaiting(true), 5000);
    return () => window.clearTimeout(timer);
  }, [state.status, state.lang, done]);
  const title =
    state.status === "reading"
      ? "正在识别文字…"
      : state.status === "translating"
        ? waiting && !done ? "等待服务响应…" : total
          ? `正在翻译 ${done}/${total} 段…`
          : "正在翻译…"
        : state.status === "error"
          ? "翻译没有完成"
          : `已翻译为${state.target ?? ""}`;
  return (
    <div ref={panel} className="translate-panel inplace-bar acrylic" role="status" aria-label="原位翻译">
      <header onPointerDown={e => {
        if (e.button || (e.target as HTMLElement).closest("button")) return;
        const bar = panel.current!;
        offset.current = { x: e.clientX - bar.offsetLeft, y: e.clientY - bar.offsetTop };
        e.currentTarget.setPointerCapture(e.pointerId);
      }} onPointerMove={e => {
        if (offset.current && e.currentTarget.hasPointerCapture(e.pointerId)) {
          place(e.clientX - offset.current.x, e.clientY - offset.current.y);
        }
      }} onLostPointerCapture={() => { offset.current = null; }}
        onDoubleClick={() => { panel.current?.removeAttribute("style"); }}>
        <Languages size={15} strokeWidth={2} />
        <span>{title}</span>
        {state.status === "done" && <small>{state.provider}</small>}
        <button className="icon-btn" onClick={p.onClose} aria-label="关闭译文" data-tip="关闭译文 (Esc)">
          <X size={14} strokeWidth={2} />
        </button>
      </header>
      {(state.status === "reading" || state.status === "translating") && <div className="tp-busy" aria-busy="true" />}
      {state.status === "error" && <p className="tp-error">{state.message}</p>}
      <footer>
          <LangPicker value={codeOfTarget(state.lang)} onPick={p.onTarget} />
          {state.status === "error" && <button className="btn small" onClick={p.onRetry}>重试</button>}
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
    </div>
  );
}

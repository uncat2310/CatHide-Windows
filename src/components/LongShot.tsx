import { useAppPrefs } from "../lib/appPrefs";
import { kept, trimVisible, type Edge, type Edit, type Range } from "../lib/long";
import { Copy, Download, Minus, Pencil, Scissors, Redo2, Undo2, X } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";

/**
 * 长截图's own window, edited like a video: drag any edge to trim; with
 * ✂ on, drag across a stretch and it is cut out at once, the parts above and below joined. A seam
 * can be undone (恢复) and so can each step (撤销). 精修 / 保存 / 复制 float at the bottom on an
 * Acrylic bar.
 */

async function invoke<T>(cmd: string, args?: Record<string, unknown>) {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

type Drag = { pointer: number } & (
  | { kind: "trim"; edge: Edge; from: number; start: Edit; scale: number; next: Edit }
  | { kind: "cut"; from: number; to: number }
);
// Paint the sides last so the top/bottom hit strips don't steal the first or last 11 px.
const edges: Edge[] = ["top", "bottom", "left", "right"];

export function LongShot() {
  const { snipKeys } = useAppPrefs();
  const [url, setUrl] = useState<string | null>(null);
  const [size, setSize] = useState<{ w: number; h: number; id: number } | null>(null);
  const [edit, setEdit] = useState<Edit>({ left: 0, right: 0, top: 0, bottom: 0, cuts: [] });
  const [history, setHistory] = useState<Edit[]>([]);
  const [cutting, setCutting] = useState(false);
  const toggleCut = () => setCutting((on) => !on);
  const [future, setFuture] = useState<Edit[]>([]);
  const band = useRef<HTMLDivElement>(null);
  const follow = useRef(0);
  const pointer = useRef({ x: 0, y: 0 });
  const clearPreview = useCallback(() => {
    cancelAnimationFrame(follow.current);
    follow.current = 0;
    if (band.current) band.current.hidden = true;
  }, []);
  const [note, setNote] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [width, setWidth] = useState(600);
  const stage = useRef<HTMLDivElement>(null);
  const scroller = useRef<HTMLDivElement>(null);
  const drag = useRef<Drag | null>(null);

  const request = useRef(0);
  const load = useCallback(async () => {
    const token = ++request.current;
    try {
      // The full size first (positions are in its pixels), then a quick preview to show.
      const bytes = await invoke<ArrayBuffer>("long_image");
      if (token !== request.current) return;
      const head = new DataView(bytes, 0, 24);
      const length = head.getUint32(12, true);
      const message = new TextDecoder().decode(new Uint8Array(bytes, head.byteLength, length));
      const w = head.getUint32(0, true), h = head.getUint32(4, true);
      const blob = new Blob([new Uint8Array(bytes, head.byteLength + length)], { type: "image/png" });
      drag.current = null;
      clearPreview();
      setFuture([]);
      setSize({ w, h, id: head.getUint32(8, true) });
      const original: Edit = { left: 0, right: w, top: 0, bottom: h, cuts: [] };
      const left = head.getUint32(16, true), right = head.getUint32(20, true);
      setEdit({ ...original, left, right });
      setHistory(left || right < w ? [original] : []);
      setUrl(URL.createObjectURL(blob));
      setCutting(false);
      scroller.current?.scrollTo(0, 0);
      setNote(message || null);
    } catch (e) {
      // Made ahead while the page still scrolls: nothing to show yet.
      if (token === request.current && !String(e).includes("没有长截图")) setNote(String(e));
    }
  }, []);
  useEffect(() => {
    let cancelled = false;
    let off: (() => void) | undefined;
    void import("@tauri-apps/api/event").then(async ({ listen }) => {
      const stop = await listen("long-ready", () => void load());
      if (cancelled) return stop();
      off = stop;
      await load();
    });
    return () => {
      cancelled = true;
      request.current++;
      off?.();
    };
  }, [load]);
  useEffect(() => () => { if (url) URL.revokeObjectURL(url); }, [url]);

  // Shown as wide as the window allows (never wider than the picture).
  useLayoutEffect(() => {
    const s = scroller.current;
    if (!s || !size) return;
    const fit = () => setWidth(Math.min(size.w, Math.max(200, s.clientWidth - 32)));
    fit();
    const ro = new ResizeObserver(fit);
    ro.observe(s);
    return () => ro.disconnect();
  }, [size]);

  const k = size ? width / size.w : 1;
  const { left, right, top, bottom, cuts } = edit;
  const segs = useMemo(() => kept({ top, bottom, cuts }), [top, bottom, cuts]);
  const total = segs.reduce((n, [a, b]) => n + b - a, 0);

  /** Picture row under a point of the stage (y from its top, as shown). */
  const toImage = (y: number) => {
    let at = 0;
    for (const [a, b] of segs) {
      const h = (b - a) * k;
      if (y <= at + h) return a + Math.max(0, y - at) / k;
      at += h;
    }
    return segs.length ? segs[segs.length - 1][1] : 0;
  };
  const stageY = (clientY: number) => clientY - (stage.current?.getBoundingClientRect().top ?? 0);

  const commit = (next: Edit) => {
    setFuture([]);
    setHistory((h) => [...h.slice(-49), edit]);
    setEdit(next);
  };
  const undo = () => {
    if (history.length) {
      setFuture((f) => [...f, edit]);
      setEdit(history[history.length - 1]);
      setHistory(history.slice(0, -1));
    }
  };

  const redo = () => {
    if (!future.length) return;
    setHistory((h) => [...h, edit]);
    setEdit(future[future.length - 1]);
    setFuture(future.slice(0, -1));
  };

  const startTrim = (edge: Edge, e: React.PointerEvent) => {
    if (busy || drag.current || e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    e.currentTarget.setPointerCapture(e.pointerId);
    const from = edge === "left" || edge === "right" ? e.clientX : stageY(e.clientY);
    drag.current = { pointer: e.pointerId, kind: "trim", edge, from, start: edit, scale: k, next: edit };
  };

  const cancelDrag = useCallback(() => {
    drag.current = null;
    clearPreview();
  }, [clearPreview]);
  useEffect(() => {
    window.addEventListener("blur", cancelDrag);
    return () => { window.removeEventListener("blur", cancelDrag); clearPreview(); };
  }, [cancelDrag, clearPreview]);
  useLayoutEffect(cancelDrag, [width, cancelDrag]);

  // Only the overlay changes during a gesture. Relayout, trim and undo history commit once on release.
  const paint = () => {
    const d = drag.current, el = band.current;
    if (!d || !size || !el) return;
    const y = Math.max(0, Math.min(total * k, stageY(pointer.current.y)));
    const w = (right - left) * k;
    let x = 0, dx = w, a = 0, b = total * k;
    if (d.kind === "trim") {
      const side = d.edge === "left" || d.edge === "right";
      const delta = (side ? pointer.current.x : stageY(pointer.current.y)) - d.from;
      d.next = trimVisible(d.start, d.edge, delta / d.scale, size.w, size.h);
      if (side) {
        const start = d.edge === "left" ? 0 : w;
        const end = (d.next[d.edge] - left) * k;
        x = Math.min(start, end);
        dx = Math.abs(end - start);
      } else {
        const n = kept(d.next).reduce((sum, [lo, hi]) => sum + hi - lo, 0);
        const offset = (total - n) * k;
        if (d.edge === "top") { a = Math.min(0, offset); b = Math.max(0, offset); }
        else { a = b - Math.max(0, offset); b -= Math.min(0, offset); }
      }
      el.className = "long-band trim";
    } else {
      d.to = y;
      a = Math.min(d.from, y);
      b = Math.max(d.from, y);
      el.className = "long-band";
    }
    el.hidden = false;
    Object.assign(el.style, { top: a + "px", height: (b - a) + "px", left: x + "px", width: dx + "px" });
  };
  const scrollTick = () => {
    follow.current = 0;
    const s = scroller.current, d = drag.current;
    if (!s || !d || (d.kind === "trim" && (d.edge === "left" || d.edge === "right"))) return;
    const y = pointer.current.y, before = s.scrollTop;
    const delta = y - Math.max(36, Math.min(s.clientHeight - 82, y));
    if (!delta) return;
    s.scrollTop += Math.max(-24, Math.min(24, delta * 0.5));
    if (s.scrollTop === before) return;
    paint();
    follow.current = requestAnimationFrame(scrollTick);
  };
  const move = (e: React.PointerEvent) => {
    if (drag.current?.pointer !== e.pointerId) return;
    pointer.current = { x: e.clientX, y: e.clientY };
    paint();
    if (!follow.current && e.type === "pointermove") follow.current = requestAnimationFrame(scrollTick);
  };
  const cancelPointer = (e: React.PointerEvent) => {
    if (drag.current?.pointer === e.pointerId) cancelDrag();
  };
  const up = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d || d.pointer !== e.pointerId) return;
    move(e);
    drag.current = null;
    clearPreview();
    if (d.kind === "trim") {
      if (d.next[d.edge] !== d.start[d.edge]) commit(d.next);
      return;
    }
    const y0 = Math.min(d.from, d.to), y1 = Math.max(d.from, d.to);
    if (y1 - y0 < 4) return;
    const a = Math.round(toImage(y0)), b = Math.round(toImage(y1));
    if (b <= a) return;
    const next = { ...edit, cuts: [...edit.cuts, [a, b] as Range] };
    if (kept(next).length) commit(next);
    else setNote("请至少保留一行图片");
  };

  const act = async (action: "copy" | "save" | "edit") => {
    if (!size || busy || drag.current) return;
    setBusy(action);
    try {
      await invoke("long_action", { id: size.id, action, ranges: segs, columns: [left, right] });
    } catch (e) {
      setNote(String(e));
    } finally {
      setBusy(null);
    }
  };
  // X is already the dedicated cut shortcut in this window.
  const editKey = !snipKeys[5] ? "" : snipKeys[5] === 88 ? "E" : String.fromCharCode(snipKeys[5]);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape" && drag.current) return cancelDrag();
      if (busy || drag.current) return;
      const ctrl = e.ctrlKey || e.metaKey;
      const letter = e.key === "Process" || e.isComposing ? e.code.replace(/^(Key|Digit)/, "").toLowerCase() : e.key.toLowerCase();
      if (editKey && !ctrl && !e.altKey && !e.repeat && letter === editKey.toLowerCase()) {
        e.preventDefault();
        void act("edit");
      } else if (ctrl && (letter === "y" || (letter === "z" && e.shiftKey))) (e.preventDefault(), redo());
      else if (ctrl && letter === "z") (e.preventDefault(), undo());
      else if (ctrl && e.key.toLowerCase() === "c") void act("copy");
      else if (ctrl && e.key.toLowerCase() === "s") (e.preventDefault(), void act("save"));
      else if (e.key === "Escape") setCutting(false);
      else if (!ctrl && !e.repeat && e.key.toLowerCase() === "x") toggleCut();
      else if (!ctrl && !e.altKey && scroller.current) {
        // Moving along the picture from the keyboard (Shift: further per press).
        const s = scroller.current;
        const behavior = e.repeat || matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth";
        const step = e.shiftKey ? 260 : 80;
        const by: Record<string, number> = { ArrowDown: step, ArrowUp: -step, PageDown: s.clientHeight * 0.9, PageUp: -s.clientHeight * 0.9 };
        if (e.key in by) (e.preventDefault(), s.scrollBy({ top: by[e.key], behavior }));
        else if (e.key === "Home" || e.key === "End") {
          // A boundary jump should leave the trim handle ready for the next drag.
          e.preventDefault();
          s.scrollTop = e.key === "Home" ? 0 : s.scrollHeight;
        }
      }
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [busy, editKey, history, future, size, edit, segs]);

  // Where the seams are (as shown), and which cuts each one stands for.
  const seams: { y: number; gap: Range }[] = [];
  {
    let at = 0;
    segs.forEach(([a, b], i) => {
      at += (b - a) * k;
      if (i < segs.length - 1) seams.push({ y: at, gap: [b, segs[i + 1][0]] });
    });
  }
  const restore = (gap: Range) => commit({ ...edit, cuts: edit.cuts.filter(([a, b]) => b <= gap[0] || a >= gap[1]) });

  return (
    <div className={cutting ? "long cut" : "long"}>
      <div className="long-drag" data-tauri-drag-region />
      <span className="long-win">
        <button aria-label="最小化" onClick={() => void import("@tauri-apps/api/window").then(({ getCurrentWindow }) => getCurrentWindow().minimize())}>
          <Minus size={15} strokeWidth={1.8} />
        </button>
        <button className="close" aria-label="关闭" onClick={() => void import("@tauri-apps/api/window").then(({ getCurrentWindow }) => getCurrentWindow().close())}>
          <X size={15} strokeWidth={1.8} />
        </button>
      </span>
      <div className="long-scroll soft-scroll" ref={scroller} onScroll={() => { if (drag.current) paint(); }}>
        {url && size && (
          <div
            className="long-stage"
            ref={stage}
            style={{ width }}
            onPointerMove={move}
            onPointerUp={up}
            onPointerCancel={cancelPointer}
            onLostPointerCapture={cancelPointer}
            onPointerDown={(e) => {
              if (busy || drag.current || e.button !== 0 || !cutting || !(e.target as HTMLElement).closest(".long-frame") || (e.target as HTMLElement).closest("button")) return;
              e.preventDefault();
              const y = stageY(e.clientY);
              e.currentTarget.setPointerCapture(e.pointerId);
              drag.current = { pointer: e.pointerId, kind: "cut", from: y, to: y };
              pointer.current = { x: e.clientX, y: e.clientY };
            }}
          >
            <div style={{ clipPath: left === 0 && right === size.w ? undefined : `inset(0 ${(size.w - right) * k}px 0 ${left * k}px)` }}>
              {segs.map(([a, b]) => (
                <div
                  key={`${a}-${b}`}
                  className="long-seg"
                  style={{ height: (b - a) * k, backgroundImage: `url(${url})`, backgroundSize: `${width}px ${size.h * k}px`, backgroundPosition: `0 ${-a * k}px` }}
                />
              ))}
            </div>
            <div className="long-frame" style={{ left: left * k, width: (right - left) * k, "--half-width": `${(right - left) * k / 2}px` } as React.CSSProperties}>
              {seams.map((s) => (
                <div key={`${s.gap[0]}-${s.gap[1]}`} className="long-seam" style={{ top: s.y }}>
                  <button className="seam-btn acrylic" disabled={!!busy} onClick={() => restore(s.gap)} data-tip="恢复剪掉的这一段">
                    <Undo2 size={13} strokeWidth={2} />
                    恢复
                  </button>
                </div>
              ))}
              <div ref={band} className="long-band" hidden />
              {edges.map((edge) => (
                <div key={edge} className={`long-edge ${edge}`} onPointerDown={(e) => startTrim(edge, e)}>
                  <i />
                </div>
              ))}
            </div>
          </div>
        )}
      </div>
      {note && (
        <p className="long-note" role="status" onClick={() => setNote(null)}>
          {note}
        </p>
      )}
      <div className="long-pill acrylic" role="toolbar" aria-label="长截图">
        {size && (
          <small>
            {right - left} × {total}
          </small>
        )}
        <button className={cutting ? "lp on" : "lp"} disabled={!size || !!busy} onClick={toggleCut} aria-pressed={cutting} data-tip="拖选中段，松手剪掉 (X)">
          <Scissors size={15} strokeWidth={1.9} />
          剪掉一段
        </button>
        <button className="lp" onClick={undo} disabled={!history.length || !!busy} aria-label="撤销" data-tip="撤销 (Ctrl+Z)">
          <Undo2 size={15} strokeWidth={1.9} />
        </button>
        <button className="lp" onClick={redo} disabled={!future.length || !!busy} aria-label="重做" data-tip="重做 (Ctrl+Y)">
          <Redo2 size={15} strokeWidth={1.9} />
        </button>
        <span className="lp-sep" />
        <button className="lp" disabled={!size || !!busy} onClick={() => void act("edit")} data-tip={editKey ? `进入精修 (${editKey})` : "进入精修"}>
          <Pencil size={15} strokeWidth={1.9} />
          {busy === "edit" ? "正在打开…" : "精修"}
        </button>
        <button className="lp" disabled={!size || !!busy} onClick={() => void act("save")} data-tip="保存 (Ctrl+S)">
          <Download size={15} strokeWidth={1.9} />
          {busy === "save" ? "保存中…" : "保存"}
        </button>
        <button className="lp primary" disabled={!size || !!busy} onClick={() => void act("copy")} data-tip="复制 (Ctrl+C)">
          <Copy size={15} strokeWidth={1.9} />
          {busy === "copy" ? "复制中…" : "复制"}
        </button>
      </div>
    </div>
  );
}

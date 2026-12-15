import { useAppPrefs } from "../lib/appPrefs";
import { kept, type Edit, type Range } from "../lib/long";
import { Copy, Download, Minus, Pencil, Scissors, Undo2, X } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";

/**
 * 长截图's own window, edited like a video: drag the picture's top or bottom edge to trim; with
 * ✂ on, drag across a stretch and it is cut out at once, the parts above and below joined. A seam
 * can be undone (恢复) and so can each step (撤销). 精修 / 保存 / 复制 float at the bottom on an
 * Acrylic bar.
 */

async function invoke<T>(cmd: string, args?: Record<string, unknown>) {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

type Drag = { kind: "top" | "bottom"; startY: number; start: number } | { kind: "cut"; from: number; to: number };

export function LongShot() {
  const { snipKeys } = useAppPrefs();
  const [url, setUrl] = useState<string | null>(null);
  const [size, setSize] = useState<{ w: number; h: number; id: number } | null>(null);
  const [edit, setEdit] = useState<Edit>({ top: 0, bottom: 0, cuts: [] });
  const [history, setHistory] = useState<Edit[]>([]);
  const [cutting, setCutting] = useState(false);
  const [band, setBand] = useState<Range | null>(null);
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
      const head = new DataView(bytes, 0, 16);
      const length = head.getUint32(12, true);
      const message = new TextDecoder().decode(new Uint8Array(bytes, 16, length));
      const w = head.getUint32(0, true), h = head.getUint32(4, true);
      const blob = new Blob([new Uint8Array(bytes, 16 + length)], { type: "image/png" });
      drag.current = null;
      setBand(null);
      setSize({ w, h, id: head.getUint32(8, true) });
      setEdit({ top: 0, bottom: h, cuts: [] });
      setHistory([]);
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
  const segs = useMemo(() => size ? kept(edit) : [], [size, edit]);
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
    setHistory((h) => [...h.slice(-49), edit]);
    setEdit(next);
  };
  const undo = () => {
    if (history.length) {
      setEdit(history[history.length - 1]);
      setHistory(history.slice(0, -1));
    }
  };

  useEffect(() => {
    const move = (e: PointerEvent) => {
      const d = drag.current;
      if (!d || !size) return;
      if (d.kind === "cut") {
        d.to = stageY(e.clientY);
        setBand([Math.min(d.from, d.to), Math.max(d.from, d.to)]);
      } else {
        const v = d.start + (e.clientY - d.startY) / k;
        const min = 24;
        if (d.kind === "top") setEdit((x) => ({ ...x, top: Math.round(Math.max(0, Math.min(v, (segs[0]?.[1] ?? x.bottom) - min))) }));
        else setEdit((x) => ({ ...x, bottom: Math.round(Math.min(size.h, Math.max(v, (segs[segs.length - 1]?.[0] ?? x.top) + min))) }));
      }
      // Near the window's edge: keep scrolling.
      const s = scroller.current;
      if (s) {
        if (e.clientY < 70) s.scrollTop -= 20;
        else if (e.clientY > window.innerHeight - 110) s.scrollTop += 20;
      }
    };
    const up = () => {
      const d = drag.current;
      drag.current = null;
      if (d?.kind === "cut") {
        setBand(null);
        const [y0, y1] = [Math.min(d.from, d.to), Math.max(d.from, d.to)];
        if (y1 - y0 >= 4) {
          const a = Math.round(toImage(y0)), b = Math.round(toImage(y1));
          if (b > a) {
            const next = { ...edit, cuts: [...edit.cuts, [a, b] as Range] };
            if (kept(next).length) commit(next);
            else setNote("请至少保留一行图片");
          }
        }
      }
    };
    const cancel = () => {
      drag.current = null;
      setBand(null);
    };
    window.addEventListener("pointercancel", cancel);
    window.addEventListener("blur", cancel);
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    return () => {
      window.removeEventListener("pointercancel", cancel);
      window.removeEventListener("blur", cancel);
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
  }, [size, edit, segs, k]);

  const act = async (action: "copy" | "save" | "edit") => {
    if (!size || busy || drag.current) return;
    setBusy(action);
    try {
      await invoke("long_action", { id: size.id, action, ranges: segs });
    } catch (e) {
      setNote(String(e));
    } finally {
      setBusy(null);
    }
  };
  // X is already the dedicated cut shortcut in this window.
  const editKey = snipKeys[5] === 88 ? "E" : String.fromCharCode(snipKeys[5]);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (busy || drag.current) return;
      const ctrl = e.ctrlKey || e.metaKey;
      const letter = e.key === "Process" || e.isComposing ? e.code.replace(/^(Key|Digit)/, "").toLowerCase() : e.key.toLowerCase();
      if (!ctrl && !e.altKey && !e.repeat && letter === editKey.toLowerCase()) {
        e.preventDefault();
        void act("edit");
      } else if (ctrl && e.key.toLowerCase() === "z") (e.preventDefault(), undo());
      else if (ctrl && e.key.toLowerCase() === "c") void act("copy");
      else if (ctrl && e.key.toLowerCase() === "s") (e.preventDefault(), void act("save"));
      else if (e.key === "Escape" && cutting) setCutting(false);
      else if (!ctrl && e.key.toLowerCase() === "x") setCutting((c) => !c);
      else if (!ctrl && !e.altKey && scroller.current) {
        // Moving along the picture from the keyboard (Shift: further per press).
        const s = scroller.current;
        const behavior = e.repeat || matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth";
        const step = e.shiftKey ? 260 : 80;
        const by: Record<string, number> = { ArrowDown: step, ArrowUp: -step, PageDown: s.clientHeight * 0.9, PageUp: -s.clientHeight * 0.9 };
        if (e.key in by) (e.preventDefault(), s.scrollBy({ top: by[e.key], behavior }));
        else if (e.key === "Home" || e.key === "End") (e.preventDefault(), s.scrollTo({ top: e.key === "Home" ? 0 : s.scrollHeight, behavior }));
      }
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [busy, cutting, editKey, history, size, segs]);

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
    <div className={cutting ? "long cutting" : "long"}>
      <div className="long-drag" data-tauri-drag-region />
      <span className="long-win">
        <button aria-label="最小化" onClick={() => void import("@tauri-apps/api/window").then(({ getCurrentWindow }) => getCurrentWindow().minimize())}>
          <Minus size={15} strokeWidth={1.8} />
        </button>
        <button className="close" aria-label="关闭" onClick={() => void import("@tauri-apps/api/window").then(({ getCurrentWindow }) => getCurrentWindow().close())}>
          <X size={15} strokeWidth={1.8} />
        </button>
      </span>
      <div className="long-scroll soft-scroll" ref={scroller}>
        {url && size && (
          <div
            className="long-stage"
            ref={stage}
            style={{ width }}
            onPointerDown={(e) => {
              if (!cutting || (e.target as HTMLElement).closest(".long-edge, .long-seam button")) return;
              e.preventDefault();
              const y = stageY(e.clientY);
              drag.current = { kind: "cut", from: y, to: y };
              setBand([y, y]);
            }}
          >
            {segs.map(([a, b]) => (
              <div
                key={`${a}-${b}`}
                className="long-seg"
                style={{ height: (b - a) * k, backgroundImage: `url(${url})`, backgroundSize: `${width}px ${size.h * k}px`, backgroundPosition: `0 ${-a * k}px` }}
              />
            ))}
            {seams.map((s) => (
              <div key={`${s.gap[0]}-${s.gap[1]}`} className="long-seam" style={{ top: s.y }}>
                <button className="seam-btn acrylic" onClick={() => restore(s.gap)} data-tip="恢复剪掉的这一段">
                  <Undo2 size={13} strokeWidth={2} />
                  恢复
                </button>
              </div>
            ))}
            {band && <div className="long-band" style={{ top: band[0], height: band[1] - band[0] }} />}
            <div className="long-edge top" onPointerDown={(e) => (e.preventDefault(), e.stopPropagation(), (drag.current = { kind: "top", startY: e.clientY, start: edit.top }), setHistory((h) => [...h.slice(-49), edit]))}>
              <i />
            </div>
            <div className="long-edge bottom" onPointerDown={(e) => (e.preventDefault(), e.stopPropagation(), (drag.current = { kind: "bottom", startY: e.clientY, start: edit.bottom }), setHistory((h) => [...h.slice(-49), edit]))}>
              <i />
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
            {size.w} × {total}
          </small>
        )}
        <button className={cutting ? "lp on" : "lp"} onClick={() => setCutting(!cutting)} aria-pressed={cutting} data-tip="在图上拖选一段，松手就剪掉，上下自动接起来 (X)">
          <Scissors size={15} strokeWidth={1.9} />
          {cutting ? "拖选要剪掉的部分" : "剪掉一段"}
        </button>
        <button className="lp" onClick={undo} disabled={!history.length} aria-label="撤销" data-tip="撤销 (Ctrl+Z)">
          <Undo2 size={15} strokeWidth={1.9} />
        </button>
        <span className="lp-sep" />
        <button className="lp" disabled={!size || !!busy} onClick={() => void act("edit")} data-tip={`进入精修 (${editKey})`}>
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

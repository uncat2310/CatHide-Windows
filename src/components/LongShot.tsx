import { Copy, Download, Minus, Pencil, Scissors, Undo2, X } from "lucide-react";
import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from "react";

/**
 * 长截图's own window, edited like a video: drag the picture's top or bottom edge to trim; with
 * ✂ on, drag across a stretch and it is cut out at once, the parts above and below joined. A seam
 * can be undone (恢复) and so can each step (撤销). 精修 / 保存 / 复制 float at the bottom on a
 * liquid-glass bar.
 */

async function invoke<T>(cmd: string, args?: Record<string, unknown>) {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

type Range = [number, number];
interface Edit {
  top: number;
  bottom: number;
  cuts: Range[];
}

/** What is kept: [top, bottom] without the cuts, as whole-row ranges in order. */
function kept({ top, bottom, cuts }: Edit): Range[] {
  const out: Range[] = [];
  let at = Math.round(top);
  const end = Math.round(bottom);
  for (const [ca, cb] of [...cuts].sort((x, y) => x[0] - y[0])) {
    const a = Math.max(Math.round(ca), at), b = Math.min(Math.round(cb), end);
    if (b <= at) continue;
    if (a > at) out.push([at, a]);
    at = Math.max(at, b);
  }
  if (end > at) out.push([at, end]);
  return out;
}

type Drag = { kind: "top" | "bottom"; startY: number; start: number } | { kind: "cut"; from: number; to: number };

export function LongShot() {
  const [url, setUrl] = useState<string | null>(null);
  const [size, setSize] = useState<{ w: number; h: number } | null>(null);
  const [edit, setEdit] = useState<Edit>({ top: 0, bottom: 0, cuts: [] });
  const [history, setHistory] = useState<Edit[]>([]);
  const [cutting, setCutting] = useState(false);
  const [band, setBand] = useState<Range | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [width, setWidth] = useState(600);
  const stage = useRef<HTMLDivElement>(null);
  const scroller = useRef<HTMLDivElement>(null);
  const drag = useRef<Drag | null>(null);

  const load = useCallback(async () => {
    try {
      // The full size first (positions are in its pixels), then a quick preview to show.
      const bytes = await invoke<ArrayBuffer>("long_image");
      const head = new DataView(bytes, 0, 8);
      const w = head.getUint32(0, true), h = head.getUint32(4, true);
      const blob = new Blob([bytes.slice(8)], { type: "image/png" });
      setSize({ w, h });
      setEdit({ top: 0, bottom: h, cuts: [] });
      setHistory([]);
      setUrl((old) => (old && URL.revokeObjectURL(old), URL.createObjectURL(blob)));
      setNote(null);
    } catch (e) {
      // Made ahead while the page still scrolls: nothing to show yet.
      if (!String(e).includes("没有长截图")) setNote(String(e));
    }
  }, []);
  useEffect(() => {
    void load();
    let off: (() => void) | undefined;
    void import("@tauri-apps/api/event").then(async ({ listen }) => (off = await listen("long-ready", () => void load())));
    return () => off?.();
  }, [load]);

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
  const segs = size ? kept(edit) : [];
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
    setHistory((h) => {
      if (!h.length) return h;
      setEdit(h[h.length - 1]);
      return h.slice(0, -1);
    });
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
          if (b > a) commit({ ...edit, cuts: [...edit.cuts, [a, b]] });
        }
      }
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    return () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
  });

  const act = async (action: "copy" | "save" | "edit") => {
    if (action === "edit") setBusy(true);
    try {
      await invoke("long_action", { action, ranges: segs });
    } catch (e) {
      setNote(String(e));
    } finally {
      setBusy(false);
    }
  };
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      const ctrl = e.ctrlKey || e.metaKey;
      if (ctrl && e.key.toLowerCase() === "z") (e.preventDefault(), undo());
      else if (ctrl && e.key.toLowerCase() === "c") void act("copy");
      else if (ctrl && e.key.toLowerCase() === "s") (e.preventDefault(), void act("save"));
      else if (e.key === "Escape" && cutting) setCutting(false);
      else if (!ctrl && e.key.toLowerCase() === "x") setCutting((c) => !c);
      else if (!ctrl && !e.altKey && scroller.current) {
        // Moving along the picture from the keyboard (Shift: further per press).
        const s = scroller.current;
        const step = e.shiftKey ? 260 : 80;
        const by: Record<string, number> = { ArrowDown: step, ArrowUp: -step, PageDown: s.clientHeight * 0.9, PageUp: -s.clientHeight * 0.9 };
        if (e.key in by) (e.preventDefault(), s.scrollBy({ top: by[e.key], behavior: e.repeat ? "auto" : "smooth" }));
        else if (e.key === "Home" || e.key === "End") (e.preventDefault(), s.scrollTo({ top: e.key === "Home" ? 0 : s.scrollHeight, behavior: "smooth" }));
      }
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  });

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
                style={{ height: (b - a) * k, backgroundImage: `url(${url})`, backgroundSize: `${width}px auto`, backgroundPosition: `0 ${-a * k}px` }}
              />
            ))}
            {seams.map((s) => (
              <div key={`${s.gap[0]}-${s.gap[1]}`} className="long-seam" style={{ top: s.y }}>
                <LiquidButton onClick={() => restore(s.gap)} tip="恢复剪掉的这一段">
                  <Undo2 size={13} strokeWidth={2} />
                  恢复
                </LiquidButton>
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
        <p className="long-note" onClick={() => setNote(null)}>
          {note}
        </p>
      )}
      <LiquidBar>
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
        <button className="lp" onClick={() => void act("edit")} data-tip="送进猫猫藏藏继续打码、标注">
          <Pencil size={15} strokeWidth={1.9} />
          {busy ? "正在打开…" : "精修"}
        </button>
        <button className="lp" onClick={() => void act("save")}>
          <Download size={15} strokeWidth={1.9} />
          保存
        </button>
        <button className="lp primary" onClick={() => void act("copy")}>
          <Copy size={15} strokeWidth={1.9} />
          复制
        </button>
      </LiquidBar>
    </div>
  );
}

/**
 * Liquid glass, as on Apple's platforms: what is behind bends near the rounded edge (an SVG
 * displacement map made for the element's size), lightly blurred and brightened, with a light rim.
 */
function useLiquid(bevel: number, strength: number) {
  const ref = useRef<HTMLDivElement & HTMLButtonElement>(null);
  const id = `liquid-${useId().replace(/[^a-zA-Z0-9]/g, "")}`;
  const [map, setMap] = useState<{ url: string; w: number; h: number } | null>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const make = () => {
      const w = Math.ceil(el.offsetWidth), h = Math.ceil(el.offsetHeight);
      if (!w || !h) return;
      setMap((m) => (m && m.w === w && m.h === h ? m : { url: displacementMap(w, h, h / 2, bevel), w, h }));
    };
    make();
    const ro = new ResizeObserver(make);
    ro.observe(el);
    return () => ro.disconnect();
  }, [bevel]);
  const svg = map && (
    <svg width="0" height="0" style={{ position: "absolute" }} aria-hidden>
      <filter id={id} x="0" y="0" width={map.w} height={map.h} filterUnits="userSpaceOnUse" colorInterpolationFilters="sRGB">
        <feImage href={map.url} x="0" y="0" width={map.w} height={map.h} result="map" preserveAspectRatio="none" />
        <feGaussianBlur in="SourceGraphic" stdDeviation="1.2" result="soft" />
        <feDisplacementMap in="soft" in2="map" scale={strength} xChannelSelector="R" yChannelSelector="G" />
      </filter>
    </svg>
  );
  return { ref, svg, filter: map ? `url(#${id})` : undefined };
}

function LiquidBar({ children }: { children: React.ReactNode }) {
  const { ref, svg, filter } = useLiquid(26, 42);
  return (
    <>
      {svg}
      <div className="long-pill liquid" ref={ref} role="toolbar" aria-label="长截图" style={{ ["--lg" as string]: filter }}>
        {children}
      </div>
    </>
  );
}

function LiquidButton({ children, onClick, tip }: { children: React.ReactNode; onClick: () => void; tip: string }) {
  const { ref, svg, filter } = useLiquid(11, 20);
  return (
    <>
      {svg}
      <button ref={ref} className="liquid-btn" onClick={onClick} data-tip={tip} style={{ ["--lg" as string]: filter }}>
        {children}
      </button>
    </>
  );
}

/** R/G = how far to look sideways / up-down (128 = straight through): strongest at the rim,
 * pointing inward, as a curved glass edge bends light. */
function displacementMap(w: number, h: number, r: number, bevelPx: number) {
  const c = new OffscreenCanvas(w, h);
  const g = c.getContext("2d")!;
  const img = g.createImageData(w, h);
  const bevel = Math.min(r, bevelPx);
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      // Nearest point on the rounded rectangle's inner "spine", and the distance to the edge.
      const cx = Math.min(Math.max(x + 0.5, r), w - r), cy = Math.min(Math.max(y + 0.5, r), h - r);
      let dx = x + 0.5 - cx, dy = y + 0.5 - cy;
      const d = Math.hypot(dx, dy);
      const toEdge = r - d;
      let s = 0;
      if (toEdge < bevel && d > 0) {
        const t = 1 - Math.max(0, toEdge) / bevel;
        s = t * t;
        dx /= d;
        dy /= d;
      } else {
        dx = dy = 0;
      }
      const i = (y * w + x) * 4;
      img.data[i] = 128 - dx * s * 127;
      img.data[i + 1] = 128 - dy * s * 127;
      img.data[i + 2] = 128;
      img.data[i + 3] = 255;
    }
  }
  g.putImageData(img, 0, 0);
  const tmp = document.createElement("canvas");
  tmp.width = w;
  tmp.height = h;
  tmp.getContext("2d")!.drawImage(c, 0, 0);
  return tmp.toDataURL();
}

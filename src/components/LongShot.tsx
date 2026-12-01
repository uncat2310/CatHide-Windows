import { Copy, Download, Minus, Pencil, RotateCcw, Scissors, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";

/**
 * 长截图's own window: the picture fills it; drag its top or bottom edge to trim, and ✂ cuts a
 * stretch out of the middle (the rest is joined). 精修 / 保存 / 复制 float at the bottom.
 */

async function invoke<T>(cmd: string, args?: Record<string, unknown>) {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

interface Cut {
  id: number;
  a: number;
  b: number;
}

type Drag = { kind: "top" | "bottom" } | { kind: "cutA" | "cutB" | "cutMove"; id: number; offset: number };

/** What is kept: [top, bottom] without the cuts, as row ranges in order. */
function kept(top: number, bottom: number, cuts: Cut[]): [number, number][] {
  const out: [number, number][] = [];
  let at = top;
  for (const c of [...cuts].sort((x, y) => x.a - y.a)) {
    const a = Math.max(c.a, top), b = Math.min(c.b, bottom);
    if (b <= at) continue;
    if (a > at) out.push([at, a]);
    at = Math.max(at, b);
  }
  if (bottom > at) out.push([at, bottom]);
  return out;
}

export function LongShot() {
  const [url, setUrl] = useState<string | null>(null);
  const [size, setSize] = useState<{ w: number; h: number } | null>(null);
  const [top, setTop] = useState(0);
  const [bottom, setBottom] = useState(0);
  const [cuts, setCuts] = useState<Cut[]>([]);
  const [note, setNote] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const img = useRef<HTMLImageElement>(null);
  const scroller = useRef<HTMLDivElement>(null);
  const drag = useRef<Drag | null>(null);
  const nextId = useRef(1);

  const load = useCallback(async () => {
    try {
      const bytes = await invoke<ArrayBuffer>("long_image");
      const blob = new Blob([bytes], { type: "image/png" });
      const bmp = await createImageBitmap(blob);
      const { width, height } = bmp;
      bmp.close();
      setSize({ w: width, h: height });
      setTop(0);
      setBottom(height);
      setCuts([]);
      setUrl((old) => (old && URL.revokeObjectURL(old), URL.createObjectURL(blob)));
      setNote(null);
    } catch (e) {
      setNote(String(e));
    }
  }, []);
  useEffect(() => {
    void load();
    let off: (() => void) | undefined;
    void import("@tauri-apps/api/event").then(async ({ listen }) => (off = await listen("long-ready", () => void load())));
    return () => off?.();
  }, [load]);

  /** Picture pixel under a screen y. */
  const toImage = (clientY: number) => {
    const r = img.current?.getBoundingClientRect();
    if (!r || !size) return 0;
    return ((clientY - r.top) / r.height) * size.h;
  };

  useEffect(() => {
    const move = (e: PointerEvent) => {
      const d = drag.current;
      if (!d || !size) return;
      const y = Math.round(toImage(e.clientY));
      const min = 24;
      if (d.kind === "top") setTop(Math.max(0, Math.min(y, bottom - min)));
      else if (d.kind === "bottom") setBottom(Math.min(size.h, Math.max(y, top + min)));
      else {
        const cd = d as Extract<Drag, { id: number }>;
        setCuts((cs) =>
          cs.map((c) => {
            if (c.id !== cd.id) return c;
            if (cd.kind === "cutA") return { ...c, a: Math.max(top, Math.min(y, c.b - 8)) };
            if (cd.kind === "cutB") return { ...c, b: Math.min(bottom, Math.max(y, c.a + 8)) };
            const h = c.b - c.a;
            const a = Math.max(top, Math.min(y - cd.offset, bottom - h));
            return { ...c, a, b: a + h };
          }),
        );
      }
      // Near the window's edge: keep scrolling.
      const s = scroller.current;
      if (s) {
        if (e.clientY < 60) s.scrollTop -= 18;
        else if (e.clientY > window.innerHeight - 60) s.scrollTop += 18;
      }
    };
    const up = () => (drag.current = null);
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    return () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
  });

  /** ✂: a stretch in the middle of what is on screen now, to drag into place. */
  const addCut = () => {
    if (!size) return;
    const mid = toImage(window.innerHeight / 2);
    const r = img.current!.getBoundingClientRect();
    const perScreen = (window.innerHeight / r.height) * size.h;
    const h = Math.max(40, Math.round(perScreen * 0.18));
    const a = Math.round(Math.max(top, Math.min(mid - h / 2, bottom - h)));
    setCuts((cs) => [...cs, { id: nextId.current++, a, b: a + h }]);
  };

  const ranges = size ? kept(top, bottom, cuts) : [];
  const total = ranges.reduce((n, [a, b]) => n + b - a, 0);
  const changed = !!size && (top > 0 || bottom < size.h || cuts.length > 0);

  const act = async (action: "copy" | "save" | "edit") => {
    setBusy(action === "edit" ? "正在打开…" : null);
    try {
      await invoke("long_action", { action, ranges });
      if (action === "save") setBusy(null);
    } catch (e) {
      setNote(String(e));
      setBusy(null);
    }
  };
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "c") void act("copy");
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") (e.preventDefault(), void act("save"));
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  });

  const pct = (y: number) => `${(y / (size?.h || 1)) * 100}%`;
  const edge = (kind: "top" | "bottom", y: number) => (
    <div
      className={`long-edge ${kind}`}
      style={{ top: `calc(${pct(y)} - 10px)` }}
      onPointerDown={(e) => (e.preventDefault(), (drag.current = { kind }))}
      role="slider"
      aria-label={kind === "top" ? "顶部边缘：向下拖可以裁掉" : "底部边缘：向上拖可以裁掉"}
      aria-valuenow={y}
    >
      <span />
    </div>
  );

  return (
    <div className="long">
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
          <div className="long-stage">
            <img ref={img} src={url} alt="长截图" draggable={false} />
            <div className="long-shade" style={{ top: 0, height: pct(top) }} />
            <div className="long-shade" style={{ top: pct(bottom), bottom: 0 }} />
            {cuts.map((c) => (
              <div key={c.id} className="long-cut" style={{ top: pct(c.a), height: `calc(${pct(c.b)} - ${pct(c.a)})` }}>
                <div className="long-cut-body" onPointerDown={(e) => (e.preventDefault(), (drag.current = { kind: "cutMove", id: c.id, offset: toImage(e.clientY) - c.a }))}>
                  <span>
                    <Scissors size={13} strokeWidth={2} />
                    这段会剪掉，上下接起来
                  </span>
                  <button aria-label="不剪这段" onPointerDown={(e) => e.stopPropagation()} onClick={() => setCuts((cs) => cs.filter((x) => x.id !== c.id))}>
                    <X size={13} strokeWidth={2} />
                  </button>
                </div>
                <div className="long-cut-edge a" onPointerDown={(e) => (e.preventDefault(), (drag.current = { kind: "cutA", id: c.id, offset: 0 }))} />
                <div className="long-cut-edge b" onPointerDown={(e) => (e.preventDefault(), (drag.current = { kind: "cutB", id: c.id, offset: 0 }))} />
              </div>
            ))}
            {edge("top", top)}
            {edge("bottom", bottom)}
          </div>
        )}
      </div>
      {note && <p className="long-note">{note}</p>}
      <div className="long-pill" role="toolbar" aria-label="长截图">
        {size && (
          <small>
            {size.w} × {total}
          </small>
        )}
        <button className="lp" onClick={addCut} data-tip="剪掉中间一段，上下接起来">
          <Scissors size={15} strokeWidth={1.9} />
          剪掉一段
        </button>
        {changed && (
          <button className="lp" onClick={() => size && (setTop(0), setBottom(size.h), setCuts([]))} data-tip="还原">
            <RotateCcw size={15} strokeWidth={1.9} />
          </button>
        )}
        <span className="lp-sep" />
        <button className="lp" onClick={() => void act("edit")} data-tip="送进猫猫藏藏继续打码、标注">
          <Pencil size={15} strokeWidth={1.9} />
          {busy ?? "精修"}
        </button>
        <button className="lp" onClick={() => void act("save")}>
          <Download size={15} strokeWidth={1.9} />
          保存
        </button>
        <button className="lp primary" onClick={() => void act("copy")}>
          <Copy size={15} strokeWidth={1.9} />
          复制
        </button>
      </div>
    </div>
  );
}

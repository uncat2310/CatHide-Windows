import { Copy, Download, Pencil, Scissors } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";

/**
 * 长截图's own window: the whole picture, fitted to the width, with a trim line at the top and the
 * bottom to drag (as on a phone); then 复制 / 保存 / 精修 the part between them.
 */

async function invoke<T>(cmd: string, args?: Record<string, unknown>) {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

export function LongShot() {
  const [url, setUrl] = useState<string | null>(null);
  const [size, setSize] = useState<{ w: number; h: number } | null>(null);
  const [top, setTop] = useState(0);
  const [bottom, setBottom] = useState(0);
  const [note, setNote] = useState<string | null>(null);
  const img = useRef<HTMLImageElement>(null);
  const drag = useRef<{ which: "top" | "bottom"; startY: number; start: number } | null>(null);

  const load = useCallback(async () => {
    try {
      const bytes = await invoke<ArrayBuffer>("long_image");
      const blob = new Blob([bytes], { type: "image/png" });
      const next = URL.createObjectURL(blob);
      const bmp = await createImageBitmap(blob);
      setSize({ w: bmp.width, h: bmp.height });
      setTop(0);
      setBottom(bmp.height);
      setUrl((old) => (old && URL.revokeObjectURL(old), next));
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

  // Screen pixels per picture pixel, as shown.
  const scale = () => (img.current && size ? img.current.getBoundingClientRect().height / size.h : 1);
  useEffect(() => {
    const move = (e: PointerEvent) => {
      const d = drag.current;
      if (!d || !size) return;
      const v = Math.round(d.start + (e.clientY - d.startY) / scale());
      const min = 40;
      if (d.which === "top") setTop(Math.max(0, Math.min(v, bottom - min)));
      else setBottom(Math.min(size.h, Math.max(v, top + min)));
    };
    const up = () => (drag.current = null);
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    return () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
  });

  const act = async (action: "copy" | "save" | "edit") => {
    try {
      await invoke("long_action", { action, top, bottom });
      if (action === "save") setNote(null);
    } catch (e) {
      setNote(String(e));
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

  const handle = (which: "top" | "bottom", y: number) => (
    <div
      className={`long-trim ${which}`}
      style={{ top: `calc(${(y / (size?.h || 1)) * 100}% - 9px)` }}
      onPointerDown={(e) => {
        e.preventDefault();
        drag.current = { which, startY: e.clientY, start: which === "top" ? top : bottom };
      }}
      role="slider"
      aria-label={which === "top" ? "从顶部裁掉" : "从底部裁掉"}
      aria-valuenow={y}
    >
      <span />
    </div>
  );

  const trimmed = top > 0 || (size && bottom < size.h);
  return (
    <div className="long">
      <header>
        <b>长截图</b>
        {size && (
          <small>
            {size.w} × {bottom - top}
            {trimmed ? `（已裁掉 ${top + (size.h - bottom)} 像素）` : ""}
          </small>
        )}
        <span className="long-hint">
          <Scissors size={13} strokeWidth={2} />
          拖动上下两条线裁短
        </span>
        {trimmed && (
          <button className="btn small" onClick={() => size && (setTop(0), setBottom(size.h))}>
            还原
          </button>
        )}
        <button className="btn small" onClick={() => void act("edit")} data-tip="送进猫猫藏藏继续打码、标注">
          <Pencil size={13} strokeWidth={2} />
          精修
        </button>
        <button className="btn small" onClick={() => void act("save")}>
          <Download size={13} strokeWidth={2} />
          保存
        </button>
        <button className="btn small primary" onClick={() => void act("copy")}>
          <Copy size={13} strokeWidth={2} />
          复制
        </button>
      </header>
      {note && <p className="long-note">{note}</p>}
      <div className="long-scroll soft-scroll">
        {url && size && (
          <div className="long-stage">
            <img ref={img} src={url} alt="长截图" draggable={false} />
            <div className="long-shade" style={{ top: 0, height: `${(top / size.h) * 100}%` }} />
            <div className="long-shade" style={{ top: `${(bottom / size.h) * 100}%`, bottom: 0 }} />
            {handle("top", top)}
            {handle("bottom", bottom)}
          </div>
        )}
      </div>
    </div>
  );
}

import { ArrowRight, Minimize2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { contentTitle, formatBytes, formatTitle, smartCompress, type CompressResult } from "../lib/compress";
import { useDialogFocus } from "../lib/useDialogFocus";

const HALVE_KEY = "catHide.compressHalveSize";

interface Props {
  /** The current image with its masks, rotated and cropped. */
  render: () => Promise<OffscreenCanvas>;
  onCopy: (r: CompressResult) => void;
  onSave: (r: CompressResult) => void;
  onClose: () => void;
}

/** 智能压缩 (SmartCompressSheet): what the current image compresses to, then copy or save it. */
export function SmartCompressDialog({ render, onCopy, onSave, onClose }: Props) {
  const dialog = useDialogFocus<HTMLDivElement>("input");
  const [halve, setHalve] = useState(() => {
    try {
      return localStorage.getItem(HALVE_KEY) === "true";
    } catch {
      return false;
    }
  });
  const [ready, setReady] = useState<{ key: string; result: CompressResult } | null>(null);
  const [size, setSize] = useState<[number, number] | null>(null);
  const [failed, setFailed] = useState(false);
  const canvas = useRef<Promise<OffscreenCanvas> | null>(null);
  const jobs = useRef<Partial<Record<"full" | "half", Promise<CompressResult>>>>({});
  const key = halve ? "half" : "full";
  const result = ready?.key === key ? ready.result : null;

  useEffect(() => {
    let live = true;
    setFailed(false);
    canvas.current ??= render().then(c => {
      setSize([c.width, c.height]);
      return c;
    });
    // Rapidly switching sizes reuses each pending encode as well as the rendered source.
    const source = canvas.current;
    jobs.current[key] ??= source.then(c => smartCompress(c, halve));
    void jobs.current[key].then(
      result => { if (live) setReady({ key, result }); },
      () => {
        if (live) {
          delete jobs.current[key];
          setFailed(true);
        }
      },
    );
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);

  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
      else if (e.key === "Enter" && result && !(e.target instanceof HTMLButtonElement) && !e.repeat) onCopy(result);
    };
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, [onClose, onCopy, result]);

  const toggle = (v: boolean) => {
    setHalve(v);
    try {
      localStorage.setItem(HALVE_KEY, String(v));
    } catch {
      /* not persisted */
    }
  };
  const saved = result ? Math.max(0, 1 - result.bytes.length / Math.max(1, result.originalBytes)) : 0;

  return (
    <div className="scrim" onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
      <div ref={dialog} tabIndex={-1} className="dialog compress acrylic soft-scroll" role="dialog" aria-modal="true" aria-labelledby="compress-title">
        <h2 id="compress-title" className="compress-title">
          <Minimize2 size={16} strokeWidth={2.2} />
          智能压缩
        </h2>

        {result ? (
          <div className="compress-summary" role="status">
            <div className="compress-sizes">
              <span className="was">{formatBytes(result.originalBytes)}</span>
              <ArrowRight size={14} strokeWidth={2.2} />
              <span className="now">{formatBytes(result.bytes.length)}</span>
              {saved > 0.005 && <span className="saved">−{Math.round(saved * 100)}%</span>}
            </div>
            <dl>
              <dt>识别为</dt>
              <dd>{contentTitle(result.content)}</dd>
              <dt>格式</dt>
              <dd>{formatTitle(result.format)}</dd>
              <dt>尺寸</dt>
              <dd>
                {result.width} × {result.height}
              </dd>
            </dl>
          </div>
        ) : (
          <div className="compress-summary working" role="status">{failed ? "这张图片无法压缩。" : <span className="spin-row">正在压缩…</span>}</div>
        )}

        {size && Math.min(...size) < 2 ? (
          <small>图片的宽或高只有 1 像素，保留原尺寸。</small>
        ) : (
          <label className="check-row">
            <input type="checkbox" checked={halve} onChange={(e) => toggle(e.target.checked)} />
            <span>
              尺寸缩小一半
              {size && (
                <small>
                  {size[0]} × {size[1]} → {Math.floor(size[0] / 2)} × {Math.floor(size[1] / 2)} 像素
                </small>
              )}
            </span>
          </label>
        )}

        <div className="compress-foot">
          <div className="dialog-buttons">
            <button className="btn" onClick={onClose}>
              取消
            </button>
            <button className="btn" disabled={!result} onClick={() => result && onSave(result)}>
              保存…
            </button>
            <button className="btn primary" disabled={!result} onClick={() => result && onCopy(result)}>
              复制
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}

import { invoke } from "@tauri-apps/api/core";
import { Check, Palette as PaletteIcon, Pencil, Pipette, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { GlassEngine } from "../engine/engine";
import type { MaskCompositor } from "../engine/mask";
import type { ImageItem } from "../lib/images";
import { colorPixels } from "../engine/colorPixels";
import { colorValue, hex, type Format, type Hex, type Swatch } from "../lib/palette";

interface Props {
  engine: GlassEngine;
  item: ImageItem;
  compositor: React.RefObject<MaskCompositor | null>;
  onApply: (color: Hex) => void;
  onClose: () => void;
}

export function Palette({ engine, item, compositor, onApply, onClose }: Props) {
  const [rows, setRows] = useState<Swatch[]>([]);
  const [format, setFormat] = useState<Format>("HEX");
  const [point, setPoint] = useState<Swatch | null>(null);
  const [picking, setPicking] = useState(false);
  const [status, setStatus] = useState("");
  const [copied, setCopied] = useState("");
  const box = useRef<HTMLElement>(null);
  const timer = useRef(0);
  useEffect(() => {
    const focus = document.activeElement;
    const panel = box.current;
    panel?.focus({ preventScroll: true });
    return () => {
      clearTimeout(timer.current);
      if (focus instanceof HTMLElement && panel?.contains(document.activeElement)) focus.focus({ preventScroll: true });
    };
  }, []);
  useEffect(() => {
    let live = true;
    async function analyze() {
      setStatus("正在提取…");
      setRows([]);
      setPoint(null);
      try {
        const pixels = colorPixels(engine, item, compositor.current?.display ?? item.tex!);
        if (!pixels) throw Error();
        const result = await invoke<Swatch[]>("extract_colors", pixels);
        if (!live) return;
        setRows(result);
        setStatus(result.length ? "" : "图片全透明，无法取色");
      } catch {
        if (live) setStatus("无法读取图片颜色");
      }
    }
    void analyze();
    return () => { live = false; };
  }, [engine, item, compositor]);

  useEffect(() => {
    const canvas = engine.canvasEl;
    const down = (e: PointerEvent) => {
      if (e.target === canvas && e.button === 0 && !e.ctrlKey) {
        e.stopPropagation();
        e.preventDefault();
        try {
          const p = colorPixels(engine, item, compositor.current?.display ?? item.tex!, e);
          if (!p) { onClose(); return; }
          setPicking(false);
          if (!p[3]) { setStatus("此处完全透明"); return; }
          setStatus("");
          setPoint({ rgb: [p[0], p[1], p[2]], percent: 0 });
          setCopied("");
        } catch {
          setPicking(false);
          setStatus("无法读取像素");
        }
      } else if (!(e.target as Element).closest(".palette-panel, button:has([data-palette-toggle])") && e.target !== canvas) onClose();
    };
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      if (picking) setPicking(false);
      else onClose();
    };
    canvas.classList.add("picking-color");
    window.addEventListener("pointerdown", down, true);
    window.addEventListener("keydown", key, true);
    return () => {
      canvas.classList.remove("picking-color");
      window.removeEventListener("pointerdown", down, true);
      window.removeEventListener("keydown", key, true);
    };
  }, [engine, item, compositor, onClose, picking]);

  async function copy(text: string, id: string) {
    try {
      await navigator.clipboard.writeText(text);
      if (!box.current) return;
      setCopied(id);
      clearTimeout(timer.current);
      timer.current = window.setTimeout(() => setCopied(""), 1200);
    } catch { setStatus("复制失败，请重试"); }
  }

  function row(c: Swatch, single = false) {
    const value = colorValue(c.rgb, format);
    const color = hex(c.rgb);
    const id = single ? "picked" : color;
    return <div key={id} className={single ? "color-row picked" : "color-row"}>
      <button className="color-copy" aria-label={`复制 ${value}`} data-tip="复制色值" onClick={() => void copy(value, id)}>
        <i style={{ backgroundColor: color }} />
        <span>{value}</span>
        {copied === id ? <Check size={16} aria-label="已复制" /> : <small>{single ? "取样" : c.percent < 0.1 ? "<0.1%" : `${c.percent.toFixed(1)}%`}</small>}
      </button>
      <button className="icon-btn" aria-label={`用 ${color} 标注`} data-tip="用于画笔或箭头" onClick={() => onApply(color)}><Pencil size={15} /></button>
    </div>;
  }
  return <section className="translate-panel acrylic palette-panel" ref={box} tabIndex={-1} aria-label="图片取色" hidden={picking}>
    <header><PaletteIcon size={17} />图片主色
      <button className="icon-btn" aria-label="在图片上取色" data-tip="隐藏面板，点击图片取色" onClick={() => setPicking(true)}><Pipette size={17} /></button>
      <button className="icon-btn" aria-label="关闭取色" onClick={onClose}><X size={16} /></button>
    </header>
    <div className="color-formats" role="group" aria-label="颜色格式">
      {(["HEX","RGB","HSL"] as const).map(f => <button key={f} aria-pressed={f===format} onClick={() => { setCopied(""); setFormat(f); }}>{f}</button>)}
    </div>
    <div className="tp-scroll" aria-live="polite">
      {point && row(point, true)}
      {rows.map(c => row(c))}
      {status && <p role="status">{status}</p>}
    </div>
  </section>;
}

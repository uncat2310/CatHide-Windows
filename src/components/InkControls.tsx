import { useRef, type PointerEvent } from "react";
import { INK_PRESETS, MAX_INK, MIN_INK } from "../lib/model";
import { Divider } from "./Glass";

interface Props {
  arrow: boolean;
  inkWidth: number;
  curved: boolean;
  onInkWidth: (px: number) => void;
  onCurved: (curved: boolean) => void;
}

export function InkControls({ arrow, inkWidth, curved, onInkWidth, onCurved }: Props) {
  const drag = useRef<{ x: number; width: number } | null>(null);
  const wheel = useRef({ delta: 0, last: 0 });
  const scrub = (e: PointerEvent<HTMLButtonElement>) => {
    const start = drag.current;
    if (start) onInkWidth(start.width + Math.round((e.clientX - start.x) / 6));
  };
  return (
    <div className={arrow ? "ink-controls" : "ink-controls pen"} role="group" aria-label={arrow ? "箭头样式" : "画笔粗细"}
      onWheel={(e) => {
        if (e.ctrlKey || !e.deltaY || Math.abs(e.deltaY) < Math.abs(e.deltaX)) return;
        e.stopPropagation();
        const delta = e.deltaMode ? Math.sign(e.deltaY) * 60 : e.deltaY;
        const acc = wheel.current;
        if (e.timeStamp - acc.last > 300 || acc.delta * delta < 0) acc.delta = 0;
        acc.last = e.timeStamp;
        acc.delta += delta;
        if (Math.abs(acc.delta) >= 40) {
          onInkWidth(inkWidth - Math.sign(acc.delta));
          acc.delta = 0;
        }
      }}>
      {arrow && <>
        {[false, true].map((bend) => {
          const name = bend ? "弧形箭头" : "直箭头";
          return (
            <button key={name} aria-pressed={bend === curved} aria-label={name} data-tip={name + " · 按住 Shift 临时切换"}
              onClick={() => onCurved(bend)}>
              <svg aria-hidden="true" width="16" height="16" viewBox="0 0 16 16" fill="currentColor">
                <path d={bend ? "M2 14 Q1 4 8.2 4" : "M2 14 L10 6"} fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round"/>
                <path d={bend ? "M15 4 L7 8 L8.2 4 L7 0 Z" : "M14 2 L11 10 L9 7 L6 5 Z"}/>
              </svg>
            </button>
          );
        })}
        <Divider />
      </>}
      {INK_PRESETS.map((size) => (
        <button key={size} aria-label={size + " 像素"} data-tip={size + " px"} aria-pressed={size === inkWidth}
          onClick={() => onInkWidth(size)}>
          <span style={{ height: size }} />
        </button>
      ))}
      <button className="ink-number" role="slider" aria-label={arrow ? "箭头粗细" : "画笔粗细"}
        aria-valuemin={MIN_INK} aria-valuemax={MAX_INK} aria-valuenow={inkWidth} aria-valuetext={inkWidth + " 像素"}
        data-tip="左右拖动或滚轮微调 · 1–32 px"
        onPointerDown={(e) => {
          if (e.button !== 0) return;
          e.currentTarget.setPointerCapture(e.pointerId);
          drag.current = { x: e.clientX, width: inkWidth };
        }}
        onPointerMove={scrub}
        onPointerUp={scrub}
        onLostPointerCapture={() => { drag.current = null; }}
        onKeyDown={(e) => {
          if (e.ctrlKey || e.metaKey || e.altKey) return;
          const keys: Record<string, number> = { ArrowLeft: inkWidth - 1, ArrowDown: inkWidth - 1,
            ArrowRight: inkWidth + 1, ArrowUp: inkWidth + 1, Home: MIN_INK, End: MAX_INK };
          if (Object.hasOwn(keys, e.key)) { e.preventDefault(); onInkWidth(keys[e.key]); }
        }}>
        {inkWidth} px
      </button>
    </div>
  );
}

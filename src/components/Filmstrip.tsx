import { ChevronDown, Images, Plus, Trash2 } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { DockController } from "../controls/dock";
import { useEngine } from "../engine/EngineContext";
import type { ImageItem } from "../lib/images";
import { Glass } from "./Glass";
import { ContextMenu } from "./ContextMenu";

interface Props {
  images: ImageItem[];
  current: number;
  /** Zoomed in past fit and not expanded: show only a "1/5" capsule. */
  collapsed: boolean;
  /** Zoomed in: the expanded Dock gets a button to fold it back. */
  collapsible: boolean;
  onCollapse: (collapsed: boolean) => void;
  onSelect: (i: number) => void;
  onRemove: (i: number) => void;
  onAdd: () => void;
}

/**
 * Glass thumbnail Dock from the web prototype: hover magnifies in an arch (the glass widens with
 * it), the name shows above the hovered image, press-and-drag sideways switches images.
 */
export function Filmstrip(p: Props) {
  if (p.collapsed) {
    return (
      <Glass className="dock-pill" key="pill">
        <button onClick={() => p.onCollapse(false)} data-tip="点击展开图片栏" aria-label={`展开图片栏，当前第 ${p.current + 1} 张，共 ${p.images.length} 张`}>
          <Images size={14} strokeWidth={2} />
          <span>
            {p.current + 1}/{p.images.length}
          </span>
        </button>
      </Glass>
    );
  }
  return <Dock {...p} key="dock" />;
}

function Dock(p: Props) {
  const engine = useEngine();
  const strip = useRef<HTMLDivElement>(null);
  const area = useRef<HTMLDivElement>(null);
  const tip = useRef<HTMLDivElement>(null);
  const ctl = useRef<DockController | null>(null);
  const select = useRef(p.onSelect);
  select.current = p.onSelect;
  const [ctx, setCtx] = useState<{ i: number; x: number; y: number } | null>(null);
  const closeCtx = useCallback(() => setCtx(null), []);
  useEffect(() => ctl.current?.setFrozen(!!ctx), [ctx]);

  useEffect(() => {
    const c = new DockController(engine, area.current!, strip.current!, tip.current, (i) => select.current(i));
    ctl.current = c;
    return () => c.destroy();
  }, [engine]);

  // Shrink thumbnails when there are many, so the Dock never runs off-screen.
  const avail = Math.min(window.innerWidth - 32, 960) - 20 - 52;
  const tw = Math.max(30, Math.min(64, Math.floor(avail / Math.max(1, p.images.length)) - 8));
  const extraWidth = useCallback(() => ctl.current?.extraWidth ?? 0, []);

  return (
    <>
      <Glass className="dock pop" radius={22} frost={0.12} extraWidth={extraWidth}>
        <div className="dock-row" ref={area}>
          <div className="dock-thumbs" ref={strip} style={{ ["--tw" as string]: `${tw}px` }} role="listbox" aria-label="图片列表">
            {p.images.map((img, i) => (
              <button
                key={img.id}
                className={["th", i === p.current && "on", img.exported ? "exported" : img.strokes.length > 0 && "edited"].filter(Boolean).join(" ")}
                data-dock-item
                data-index={i}
                data-label={`${img.name}${img.ext ? "." + img.ext : ""}`}
                style={{ backgroundImage: `url(${img.thumb})` }}
                role="option"
                aria-selected={i === p.current}
                aria-label={img.name}
                onContextMenu={(e) => {
                  e.preventDefault();
                  setCtx({ i, x: e.clientX, y: e.clientY });
                }}
              />
            ))}
          </div>
          <button className="addt" onClick={p.onAdd} aria-label="添加图片" data-tip="添加图片">
            <Plus size={18} strokeWidth={2} />
          </button>
          {p.collapsible && (
            <button className="dock-fold" onClick={() => p.onCollapse(true)} aria-label="收起图片栏" data-tip="收起图片栏">
              <ChevronDown size={16} strokeWidth={2.2} />
            </button>
          )}
        </div>
      </Glass>
      <div className="dock-tip" ref={tip} aria-hidden="true" />
      {ctx && (
        <ContextMenu x={ctx.x} y={ctx.y} onClose={closeCtx}>
          <button
            role="menuitem"
            className="danger"
            onClick={() => {
              closeCtx();
              p.onRemove(ctx.i);
            }}
          >
            <Trash2 size={14} strokeWidth={2} />
            <span>从列表移除</span>
          </button>
        </ContextMenu>
      )}
    </>
  );
}

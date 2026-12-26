import { ChevronDown, ChevronLeft, ChevronRight, FileX2, Images, Plus, Trash2 } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { DockController } from "../controls/dock";
import { useEngine } from "../engine/EngineContext";
import { Glass } from "./Glass";
import { ContextMenu } from "./ContextMenu";

/** One tile: an image, or one page of a PDF (a PDF's pages sit together, set off by a divider). */
export interface DockTile {
  key: string;
  /** Thumbnail URL; empty until a PDF page's thumbnail has been rendered. */
  thumb: string;
  label: string;
  /** 1-based page number for a PDF page. */
  page?: number;
  /** First tile of a PDF / first tile after one: a divider goes before it. */
  groupStart: boolean;
  edited: boolean;
  exported: boolean;
}

interface Props {
  tiles: DockTile[];
  current: number;
  pageCount: number;
  onPage: (index: number) => void;
  /** Zoomed in past fit and not expanded: show only a "1/5" capsule. */
  collapsed: boolean;
  /** Zoomed in: the expanded Dock gets a button to fold it back. */
  collapsible: boolean;
  onCollapse: (collapsed: boolean) => void;
  onSelect: (i: number) => void;
  /** Remove a tile; `wholePdf` removes every page of its PDF. */
  onRemove: (i: number, wholePdf: boolean) => void;
  onAdd: () => void;
  /** These tiles are on screen without a thumbnail yet. */
  onNeedThumbs: (indices: number[]) => void;
}

const GAP = 8;
const ARROW = 30;

/**
 * Glass thumbnail Dock as in the Mac app: hover magnifies in an arch, press-and-drag sideways
 * switches images. Longer
 * lists show one window of tiles at a time, with arrows; the window follows the current tile.
 */
export function Filmstrip(p: Props) {
  if (p.collapsed) {
    return (
      <Glass className="dock-pill" key="pill">
        <button onClick={() => p.onCollapse(false)} data-tip="点击展开列表" aria-label={`展开列表，当前第 ${p.current + 1} 个，共 ${p.tiles.length} 个`}>
          <Images size={14} strokeWidth={2} />
          <span>
            {p.current + 1}/{p.tiles.length}
          </span>
        </button>
      </Glass>
    );
  }
  return <Dock {...p} key="dock" />;
}

function useWidth() {
  const [w, setW] = useState(window.innerWidth);
  useEffect(() => {
    const f = () => setW(window.innerWidth);
    window.addEventListener("resize", f);
    return () => window.removeEventListener("resize", f);
  }, []);
  return w;
}

/** Go directly to a page of this PDF. A focus change alone should never switch files. */
function PageNumber({ page, count, onPage }: { page: number; count: number; onPage: Props["onPage"] }) {
  return (
    <label className="dock-page" data-tip="输入页码后按 Enter 跳转">
      <input
        key={page}
        inputMode="numeric"
        defaultValue={page}
        aria-label={`页码，共 ${count} 页`}
        style={{ width: Math.max(28, 14 + 8 * String(count).length) }}
        onFocus={e => e.currentTarget.select()}
        onKeyDown={e => {
          if ((e.key !== "Enter" && e.key !== "Escape") || e.nativeEvent.isComposing) return;
          e.preventDefault();
          const value = /^\d+$/.test(e.currentTarget.value) ? Number(e.currentTarget.value) : 0;
          e.currentTarget.blur();
          if (e.key === "Enter" && value >= 1 && value <= count) onPage(value - 1);
        }}
        onBlur={e => { e.currentTarget.value = String(page); }}
      />
      <span>/ {count}</span>
    </label>
  );
}

function Dock(p: Props) {
  const engine = useEngine();
  const strip = useRef<HTMLDivElement>(null);
  const area = useRef<HTMLDivElement>(null);
  const ctl = useRef<DockController | null>(null);
  const select = useRef(p.onSelect);
  select.current = p.onSelect;
  const [ctx, setCtx] = useState<{ i: number; x: number; y: number } | null>(null);
  const closeCtx = useCallback(() => setCtx(null), []);
  useEffect(() => ctl.current?.setFrozen(!!ctx), [ctx]);

  useEffect(() => {
    const c = new DockController(engine, area.current!, strip.current!, (i) => select.current(i));
    ctl.current = c;
    return () => c.destroy();
  }, [engine]);

  // Tiles shrink a little when there are many; past that the Dock pages through them.
  const n = p.tiles.length;
  const page = p.pageCount > 1 ? p.tiles[p.current]?.page : undefined;
  const jump = page ? 52 + 16 * String(p.pageCount).length : 0;
  // Reserve room for file separators as well as the page field, add and collapse buttons.
  const dividers = useMemo(() => p.tiles.reduce((n, tile) => n + Number(tile.groupStart), 0), [p.tiles]);
  const avail = Math.min(useWidth() - 32, 1100) - 24 - 52 - (p.collapsible ? 36 : 0) - jump;
  const tw = Math.max(50, Math.min(64, Math.floor(avail / Math.max(1, n)) - GAP));
  const fits = Math.max(1, Math.floor((avail + GAP - 14 * dividers) / (tw + GAP)));
  const paged = n > fits;
  const room = avail - 2 * (ARROW + GAP) + GAP;
  const size = paged ? Math.max(1, Math.floor(Math.max(room / (tw + GAP + 14), (room - 14 * dividers) / (tw + GAP)))) : n;
  const [start, setStart] = useState(0);
  const first = Math.max(0, Math.min(start, n - size));
  // Keep the current tile in view when it changes (arrows may then move away from it freely).
  useEffect(() => {
    setStart((s) => {
      const f = Math.max(0, Math.min(s, n - size));
      return p.current < f || p.current >= f + size ? Math.max(0, Math.min(p.current - Math.floor(size / 2), n - size)) : f;
    });
  }, [p.current, size, n]);
  const shown = useMemo(() => p.tiles.slice(first, first + size), [p.tiles, first, size]);

  const need = p.onNeedThumbs;
  useEffect(() => {
    const missing = shown.map((t, k) => (t.thumb ? -1 : first + k)).filter((i) => i >= 0);
    if (missing.length) need(missing);
  }, [shown, first, need]);

  const ctxTile = ctx ? p.tiles[ctx.i] : null;

  return (
    <>
      <Glass className="dock pop">
        <div className="dock-row" ref={area}>
          {page != null && <PageNumber page={page} count={p.pageCount} onPage={p.onPage} />}
          {paged && (
            <button className="dock-arrow" onClick={() => setStart(Math.max(0, first - size + 1))} disabled={first === 0} aria-label="向前翻" data-tip="向前翻">
              <ChevronLeft size={17} strokeWidth={2.2} />
            </button>
          )}
          <div className="dock-thumbs" ref={strip} style={{ ["--tw" as string]: `${tw}px` }} role="listbox" aria-label="图片与 PDF 页面">
            {shown.map((t, k) => {
              const i = first + k;
              return [
                t.groupStart && k > 0 && <i key={`sep-${t.key}`} className="dock-sep" aria-hidden="true" />,
                <button
                  key={t.key}
                  className={["th", t.page && "page", i === p.current && "on", t.exported ? "exported" : t.edited && "edited"].filter(Boolean).join(" ")}
                  data-dock-item
                  data-index={i}
                  style={t.thumb ? { backgroundImage: `url(${t.thumb})` } : undefined}
                  role="option"
                  aria-selected={i === p.current}
                  onClick={e => { if (e.detail === 0) p.onSelect(i); }}
                  aria-label={t.page ? `${t.label} 第 ${t.page} 页` : t.label}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    setCtx({ i, x: e.clientX, y: e.clientY });
                  }}
                >
                  {t.page && <span className="pages">{t.page}</span>}
                </button>,
              ];
            })}
          </div>
          {paged && (
            <button className="dock-arrow" onClick={() => setStart(Math.min(n - size, first + size - 1))} disabled={first + size >= n} aria-label="向后翻" data-tip="向后翻">
              <ChevronRight size={17} strokeWidth={2.2} />
            </button>
          )}
          <button className="addt" onClick={p.onAdd} aria-label="添加文件" data-tip="添加图片或 PDF">
            <Plus size={18} strokeWidth={2} />
          </button>
          {p.collapsible && (
            <button className="dock-fold" onClick={() => p.onCollapse(true)} aria-label="收起列表" data-tip="收起列表">
              <ChevronDown size={16} strokeWidth={2.2} />
            </button>
          )}
        </div>
      </Glass>
      {ctx && ctxTile && (
        <ContextMenu x={ctx.x} y={ctx.y} onClose={closeCtx}>
          <button
            role="menuitem"
            className="danger"
            onClick={() => {
              closeCtx();
              p.onRemove(ctx.i, false);
            }}
          >
            <Trash2 size={14} strokeWidth={2} />
            <span>{ctxTile.page ? "移除这一页" : "从列表移除"}</span>
          </button>
          {ctxTile.page && (
            <button
              role="menuitem"
              className="danger"
              onClick={() => {
                closeCtx();
                p.onRemove(ctx.i, true);
              }}
            >
              <FileX2 size={14} strokeWidth={2} />
              <span>移除整个 PDF</span>
            </button>
          )}
        </ContextMenu>
      )}
    </>
  );
}

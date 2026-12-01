import { getCurrentWindow } from "@tauri-apps/api/window";
import { ChevronLeft, ChevronRight, Contrast, Copy, Crop, Eye, FileText, Folder, Image as ImageIcon, Languages, Layers, TextSelect, Minimize2, Minus, MoonStar, Pencil, Redo2, RotateCcw, ScanText, Settings, Share, Square, Sun, Undo2, X, Pin } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { THEME_NEXT, THEME_TITLE, type ThemeMode } from "../lib/model";
import type { Action } from "../lib/shortcuts";
import appIcon from "../assets/app-icon.png";
import { customCaption, inTauri, isMac, MOD } from "../lib/platform";
import { Glass } from "./Glass";
import { useDismiss } from "./useDismiss";

export interface TitleInfo {
  name: string;
  ext: string;
  dims: string | null;
  position: string | null;
  /** A PDF page: its position in the document. */
  page?: { index: number; count: number };
}

interface Props {
  hasImage: boolean;
  title: TitleInfo | null;
  multi: boolean;
  theme: ThemeMode;
  canUndo: boolean;
  canRedo: boolean;
  comparing: boolean;
  /** Cropping now, or the image has a crop / rotation applied. */
  cropActive: boolean;
  /** Current shortcut for an action, for tooltips. */
  sc: (a: Action) => string;
  onSettings: () => void;
  onBack: () => void;
  onOpen: () => void;
  onExport: (batch: boolean) => void;
  /** 智能压缩 of the current image. */
  onCompress: () => void;
  /** 贴到屏幕 (Windows): the current picture pinned on top of everything. */
  onPin?: () => void;
  /** The current item is a PDF page (导出 writes the whole PDF). */
  isPdf: boolean;
  /** Files with edits, for 批量导出. */
  batchCount: number;
  onUndo: () => void;
  onRedo: () => void;
  onClear: () => void;
  onCrop: () => void;
  /** 自动识别 is available (Windows build, not busy) / showing suggestions. */
  canDetect: boolean;
  detectActive: boolean;
  onDetect: () => void;
  /** 识别文字 / 翻译 the current image / page (Windows app); undefined hides the buttons. */
  onOcr?: () => void;
  ocrActive: boolean;
  onTranslate?: () => void;
  translateActive: boolean;
  onCompare: (on: boolean) => void;
  onTheme: (t: ThemeMode) => void;
  onRename: (stem: string) => void;
  /** Go to a page of the current PDF (0-based). */
  onPage: (index: number) => void;
}

const ICON = { size: 17, strokeWidth: 1.75 };

/**
 * The 52px bar the Mac app gets from its transparent window toolbar: navigation group on the
 * left, file name in the middle, edit group and appearance on the right. On Windows it is also
 * the window's drag region and carries the caption buttons.
 */
export function TitleBar(p: Props) {
  return isMac ? <MacTitleBar {...p} /> : <WinTitleBar {...p} />;
}

/** Mac: same arrangement as the SwiftUI toolbar (traffic lights, nav group, centred title, edit group). */
function MacTitleBar(p: Props) {
  return (
    <header className="titlebar mac" data-tauri-drag-region>
      {p.hasImage && (
        <Glass className="capsule" role="toolbar" aria-label="文件">
          <BackButton {...p} />
          <OpenButton {...p} />
          <ExportButton {...p} />
          <SettingsButton {...p} />
        </Glass>
      )}
      {p.hasImage && p.title && (
        <div className="tb-center" data-tauri-drag-region>
          <Glass className="capsule tb-title">
            <TitleContent info={p.title} onRename={p.onRename} onPage={p.onPage} />
          </Glass>
        </div>
      )}
      <div className="tb-right">
        {p.hasImage && (
          <Glass className="capsule" role="toolbar" aria-label="编辑">
            <EditButtons {...p} />
          </Glass>
        )}
        <ThemeButton {...p} />
      </div>
    </header>
  );
}

/**
 * Windows: the two toolbars hug the centred file name — [file · theme] [name] [edit] — so the
 * middle reads as one balanced group, while the corners hold the app icon (left) and the
 * caption buttons (right), as in other Windows apps. The theme toggle lives in the left toolbar,
 * or next to the caption buttons on the home screen.
 */
function WinTitleBar(p: Props) {
  const themeBtn = (
    <button className="tbtn" onClick={() => p.onTheme(THEME_NEXT[p.theme])} data-tip={themeTitle(p.theme)} aria-label="外观主题">
      <ThemeIcon theme={p.theme} />
    </button>
  );
  return (
    <header className={p.hasImage ? "titlebar win has-image" : "titlebar win"} data-tauri-drag-region>
      <div className="tb-side left" data-tauri-drag-region>
        <div className="app-id" data-tauri-drag-region>
          <img src={appIcon} alt="" width={20} height={20} draggable={false} data-tauri-drag-region />
          <span data-tauri-drag-region>猫猫藏藏</span>
        </div>
        {p.hasImage && (
          <Glass className="capsule" role="toolbar" aria-label="文件">
            <BackButton {...p} />
            <OpenButton {...p} />
            <ExportButton {...p} />
            <span className="cap-gap" aria-hidden="true" />
            {themeBtn}
            <SettingsButton {...p} />
          </Glass>
        )}
      </div>
      <div className="tb-center" data-tauri-drag-region>
        {p.hasImage && p.title && (
          <Glass className="capsule tb-title">
            <TitleContent info={p.title} onRename={p.onRename} onPage={p.onPage} />
          </Glass>
        )}
      </div>
      <div className={p.hasImage ? "tb-side right" : "tb-side right at-home"} data-tauri-drag-region>
        {p.hasImage ? (
          <Glass className="capsule" role="toolbar" aria-label="编辑">
            <EditButtons {...p} grouped />
          </Glass>
        ) : (
          // Home: nothing to edit yet, so theme and settings join the caption buttons, drawn the same way.
          <div className="caption" role="group" aria-label="外观与设置">
            <button onClick={() => p.onTheme(THEME_NEXT[p.theme])} data-tip={themeTitle(p.theme)} aria-label="外观主题">
              <ThemeIcon theme={p.theme} size={16} stroke={1.4} />
            </button>
            <button onClick={p.onSettings} data-tip={`设置 (${MOD},)`} aria-label="设置">
              <Settings size={16} strokeWidth={1.4} />
            </button>
          </div>
        )}
        {customCaption && <WindowControls />}
      </div>
    </header>
  );
}

function SettingsButton(p: Props) {
  return (
    <button className="tbtn" onClick={p.onSettings} data-tip={`设置 (${MOD},)`} aria-label="设置">
      <Settings size={17} strokeWidth={1.75} />
    </button>
  );
}

function BackButton(p: Props) {
  return (
    <button className="tbtn" onClick={p.onBack} data-tip="关闭全部文件并返回主界面" aria-label="返回">
      <ChevronLeft {...ICON} strokeWidth={2} />
    </button>
  );
}

function OpenButton(p: Props) {
  return (
    <button className="tbtn" onClick={p.onOpen} data-tip={`打开文件 (${p.sc("openImage")})`} aria-label="打开">
      <Folder {...ICON} />
    </button>
  );
}

/** 导出: 当前文件, 批量 (with several files open) and 智能压缩, as the Mac app's ExportChooser. */
function ExportButton(p: Props) {
  const [open, setOpen] = useState(false);
  const pick = (f: () => void) => () => {
    setOpen(false);
    f();
  };
  return (
    <div className="menu-anchor">
      <button className="tbtn" onClick={() => setOpen((v) => !v)} data-tip="导出" aria-label="导出" aria-haspopup="menu" aria-expanded={open}>
        <Share {...ICON} />
      </button>
      {open && (
        <Menu onClose={() => setOpen(false)} align={isMac ? "left" : "right"}>
          <div className="export-menu">
            <button role="menuitem" onClick={pick(() => p.onExport(false))}>
              {p.isPdf ? <FileText size={16} strokeWidth={1.9} /> : <ImageIcon size={16} strokeWidth={1.9} />}
              <span className="mi">
                <b>{p.isPdf ? "导出当前 PDF…" : "导出当前图片…"}</b>
                <small>原分辨率，可选 PNG / JPEG{p.isPdf ? " / PDF" : ""}</small>
              </span>
              <kbd>{p.sc("exportCurrent")}</kbd>
            </button>
            {p.multi && (
              <button role="menuitem" disabled={!p.batchCount} onClick={pick(() => p.onExport(true))}>
                <Layers size={16} strokeWidth={1.9} />
                <span className="mi">
                  <b>批量导出…</b>
                  <small>{p.batchCount ? `已修改的 ${p.batchCount} 个文件一次导出` : "还没有修改过的文件"}</small>
                </span>
              </button>
            )}
            <span className="mi-sep" />
            <button role="menuitem" onClick={pick(p.onCompress)}>
              <Minimize2 size={16} strokeWidth={1.9} />
              <span className="mi">
                <b>智能压缩…</b>
                <small>自动选格式和质量，复制或保存更小的图</small>
              </span>
            </button>
            {p.onPin && (
              <button role="menuitem" onClick={pick(p.onPin)}>
                <Pin size={16} strokeWidth={1.9} />
                <span className="mi">
                  <b>贴到屏幕</b>
                  <small>钉在最上层对照着看；拖动、滚轮缩放，双击关闭</small>
                </span>
              </button>
            )}
          </div>
        </Menu>
      )}
    </div>
  );
}

function EditButtons(p: Props & { grouped?: boolean }) {
  return (
    <>
      <button className="tbtn" onClick={p.onUndo} disabled={!p.canUndo} data-tip={`撤销上一笔 (${p.sc("undo")})`} aria-label="撤销">
        <Undo2 {...ICON} />
      </button>
      <button className="tbtn" onClick={p.onRedo} disabled={!p.canRedo} data-tip={`重做 (${p.sc("redo")})`} aria-label="重做">
        <Redo2 {...ICON} />
      </button>
      <button className="tbtn" onClick={p.onClear} disabled={!p.canUndo} data-tip="清空所有打码" aria-label="清空">
        <RotateCcw {...ICON} />
      </button>
      {p.grouped && <span className="cap-gap" aria-hidden="true" />}
      <button className={p.cropActive ? "tbtn strong active" : "tbtn strong"} onClick={p.onCrop} data-tip="裁剪与旋转" aria-label="裁剪" aria-pressed={p.cropActive}>
        <Crop {...ICON} />
      </button>
      <button
        className={p.detectActive ? "tbtn strong active" : "tbtn strong"}
        onClick={p.onDetect}
        disabled={!p.canDetect && !p.detectActive}
        data-tip={`自动识别敏感信息 (${p.sc("autoDetect")})`}
        aria-label="自动识别敏感信息"
        aria-pressed={p.detectActive}
      >
        <ScanText {...ICON} />
      </button>
      {p.onOcr && (
        <button
          className={p.ocrActive ? "tbtn strong active" : "tbtn strong"}
          onClick={p.onOcr}
          disabled={!p.canDetect && !p.ocrActive}
          data-tip={`识别图中文字 (${p.sc("ocrText")})`}
          aria-label="识别图中文字"
          aria-pressed={p.ocrActive}
        >
          <TextSelect {...ICON} />
        </button>
      )}
      {p.onTranslate && (
        <button
          className={p.translateActive ? "tbtn strong active" : "tbtn strong"}
          onClick={p.onTranslate}
          disabled={!p.canDetect && !p.translateActive}
          data-tip={`翻译图中文字 (${p.sc("translate")})`}
          aria-label="翻译图中文字"
          aria-pressed={p.translateActive}
        >
          <Languages {...ICON} />
        </button>
      )}
      <button
        className={p.comparing ? "tbtn strong active" : "tbtn strong"}
        onPointerDown={(e) => {
          e.currentTarget.setPointerCapture(e.pointerId);
          p.onCompare(true);
        }}
        onPointerUp={() => p.onCompare(false)}
        onPointerCancel={() => p.onCompare(false)}
        data-tip="按住对比原图（或按住 \ 键）"
        aria-label="按住对比原图"
        aria-pressed={p.comparing}
      >
        <Eye {...ICON} fill={p.comparing ? "currentColor" : "none"} />
      </button>
    </>
  );
}

function ThemeIcon({ theme, size = 17, stroke = 1.75 }: { theme: ThemeMode; size?: number; stroke?: number }) {
  const props = { size, strokeWidth: stroke };
  return theme === "light" ? <Sun {...props} /> : theme === "dark" ? <MoonStar {...props} /> : <Contrast {...props} />;
}

function themeTitle(theme: ThemeMode) {
  return `外观：${THEME_TITLE[theme]}（点击切换为${THEME_TITLE[THEME_NEXT[theme]]}）`;
}

/** Mac: glass circle at the far right, like the SwiftUI toolbar item. */
function ThemeButton(p: Props) {
  return (
    <Glass className="capsule round">
      <button className="tbtn" onClick={() => p.onTheme(THEME_NEXT[p.theme])} data-tip={themeTitle(p.theme)} aria-label="外观主题">
        <ThemeIcon theme={p.theme} />
      </button>
    </Glass>
  );
}

/** File name (click to rename), position badge and pixel size. */
function TitleContent({ info, onRename, onPage }: { info: TitleInfo; onRename: (stem: string) => void; onPage: (index: number) => void }) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState("");
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (editing) input.current?.select();
  }, [editing]);
  const commit = () => {
    if (draft.trim()) onRename(draft.trim());
    setEditing(false);
  };
  return (
    <>
      {editing ? (
        <div className="rename">
          <input
            ref={input}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") commit();
              if (e.key === "Escape") setEditing(false);
            }}
            onBlur={commit}
            aria-label="输入新文件名"
            placeholder="输入新文件名"
          />
          {info.ext && <span className="ext">.{info.ext}</span>}
        </div>
      ) : (
        <button
          className="title-btn"
          onClick={() => {
            setDraft(info.name);
            setEditing(true);
          }}
          data-tip="点击重命名文件"
        >
          {info.position && <span className="badge">{info.position}</span>}
          <span className="fname">
            {info.name}
            {info.ext && `.${info.ext}`}
          </span>
          {info.dims && (
            <>
              <span className="dot">·</span>
              <span className="dims">{info.dims}</span>
            </>
          )}
          <Pencil size={11} strokeWidth={2.2} className="pencil" />
        </button>
      )}
      {info.page && <Pager page={info.page} onPage={onPage} />}
    </>
  );
}

/** ‹ 3 / 120 › for PDF pages; type a number and press Enter to jump. */
function Pager({ page, onPage }: { page: { index: number; count: number }; onPage: (index: number) => void }) {
  const [draft, setDraft] = useState<string | null>(null);
  const cancelled = useRef(false);
  const go = () => {
    if (cancelled.current) {
      cancelled.current = false;
      setDraft(null);
      return;
    }
    const n = parseInt(draft ?? "", 10);
    if (n >= 1 && n <= page.count) onPage(n - 1);
    setDraft(null);
  };
  return (
    <div className="pager" role="group" aria-label="PDF 页码">
      <button onClick={() => onPage(page.index - 1)} disabled={page.index === 0} data-tip="上一页 (PageUp)" aria-label="上一页">
        <ChevronLeft size={15} strokeWidth={2.2} />
      </button>
      <span className="pg">
        <input
          value={draft ?? String(page.index + 1)}
          style={{ ["--digits" as string]: String(page.count).length }}
          onFocus={(e) => (setDraft(String(page.index + 1)), e.currentTarget.select())}
          onChange={(e) => setDraft(e.target.value.replace(/\D/g, ""))}
          onKeyDown={(e) => {
            if (e.key === "Enter") e.currentTarget.blur();
            if (e.key === "Escape") {
              cancelled.current = true;
              e.currentTarget.blur();
            }
          }}
          onBlur={go}
          aria-label={`页码，共 ${page.count} 页`}
          data-tip="输入页码后按 Enter 跳转"
        />
        <span className="total">/ {page.count} 页</span>
      </span>
      <button onClick={() => onPage(page.index + 1)} disabled={page.index >= page.count - 1} data-tip="下一页 (PageDown)" aria-label="下一页">
        <ChevronRight size={15} strokeWidth={2.2} />
      </button>
    </div>
  );
}

function WindowControls() {
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    if (!inTauri) return;
    const w = getCurrentWindow();
    let un: (() => void) | undefined;
    w.isMaximized().then(setMaximized);
    w.onResized(() => w.isMaximized().then(setMaximized)).then((u) => (un = u));
    return () => un?.();
  }, []);
  const act = (f: (w: ReturnType<typeof getCurrentWindow>) => Promise<void>) => () => {
    if (inTauri) void f(getCurrentWindow());
  };
  return (
    <div className="caption" role="group" aria-label="窗口">
      <button onClick={act((w) => w.minimize())} aria-label="最小化" data-tip="最小化">
        <Minus size={15} strokeWidth={1.4} />
      </button>
      <button onClick={act((w) => w.toggleMaximize())} aria-label={maximized ? "还原" : "最大化"} data-tip={maximized ? "还原" : "最大化"}>
        {maximized ? <Copy size={12} strokeWidth={1.4} /> : <Square size={12} strokeWidth={1.4} />}
      </button>
      <button className="close" onClick={act((w) => w.close())} aria-label="关闭" data-tip="关闭">
        <X size={16} strokeWidth={1.4} />
      </button>
    </div>
  );
}

/** Small glass popover menu that closes on outside click or Escape. */
export function Menu({ children, onClose, align, up }: { children: React.ReactNode; onClose: () => void; align: "left" | "center" | "right"; up?: boolean }) {
  const ref = useRef<HTMLDivElement>(null);
  useDismiss(ref, onClose, { includeParent: true });
  return (
    <Glass ref={ref} radius={12} frost={0.34} className={`menu ${align} ${up ? "up" : "down"}`} role="menu">
      {children}
    </Glass>
  );
}

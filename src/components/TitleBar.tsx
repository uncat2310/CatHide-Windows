import { getCurrentWindow } from "@tauri-apps/api/window";
import { ChevronLeft, ChevronRight, Contrast, Copy, Crop, Pipette, Eye, FileText, Folder, Image as ImageIcon, Languages, Layers, Shield, Minimize2, Minus, MoonStar, Pencil, Redo2, RotateCcw, ScanText, Settings, Share, Square, Sun, Undo2, X, Pin } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { THEME_NEXT, THEME_TITLE, type ThemeMode } from "../lib/model";
import type { editorShortcuts } from "../lib/shortcuts";
import appIcon from "../assets/app-icon.png";
import { customCaption, inTauri, isMac, MOD } from "../lib/platform";
import { Menu, Toolbar, type MenuEntry, type ToolbarItem } from "glisse";
import { Glass } from "./Glass";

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
  canShare: boolean;
  canUndo: boolean;
  canRedo: boolean;
  canClear: boolean;
  comparing: boolean;
  /** Cropping now, or the image has a crop / rotation applied. */
  cropActive: boolean;
  /** Current shortcut for an action, for tooltips. */
  shortcuts: ReturnType<typeof editorShortcuts>;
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
  onPalette?: () => void;
  paletteActive: boolean;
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

const ICON = { strokeWidth: 1.75 };
/** The 对比 button works while held, so it is found by its name (glisse's toolbar items take no pointer handlers). */
const COMPARE = "按住对比原图（或按住 \\ 键）";

/**
 * The 52px bar the Mac app gets from its transparent window toolbar: navigation group on the
 * left, file name in the middle, edit group and appearance on the right. On Windows it is also
 * the window's drag region and carries the caption buttons. The groups are glisse's Toolbar (each
 * group one piece of liquid glass), 导出 its Menu, the file name its Glass.
 */
export function TitleBar(p: Props) {
  return isMac ? <MacTitleBar {...p} /> : <WinTitleBar {...p} />;
}

/** Mac: same arrangement as the SwiftUI toolbar (traffic lights, nav group, centred title, edit group). */
function MacTitleBar(p: Props) {
  return (
    <header className="titlebar mac" data-tauri-drag-region>
      {p.hasImage && <Toolbar aria-label="文件" items={[[...fileGroup(p), settingsItem(p)], <ExportMenu key="export" {...p} />]} />}
      {p.hasImage && p.title && (
        <div className="tb-center" data-tauri-drag-region>
          <Glass className="capsule tb-title">
            <TitleContent info={p.title} onRename={p.onRename} onPage={p.onPage} />
          </Glass>
        </div>
      )}
      <div className="tb-right">
        {p.hasImage && <EditTools {...p} />}
        <Toolbar aria-label="外观" items={[[themeItem(p)]]} />
      </div>
    </header>
  );
}

/**
 * Windows: the toolbars hug the centred file name — [back · open · theme · settings] [导出]
 * [name] [edit] — so the middle reads as one balanced group, while the corners hold the app icon
 * (left) and the caption buttons (right), as in other Windows apps. 导出, the one action that
 * opens a menu, stands on its own after the left group. The theme toggle lives in the left
 * toolbar, or next to the caption buttons on the home screen.
 */
function WinTitleBar(p: Props) {
  return (
    <header className={p.hasImage ? "titlebar win has-image" : "titlebar win"} data-tauri-drag-region>
      <div className="tb-side left" data-tauri-drag-region>
        <div className="app-id" data-tauri-drag-region>
          <img src={appIcon} alt="" width={20} height={20} draggable={false} data-tauri-drag-region />
          <span data-tauri-drag-region>猫猫藏藏</span>
        </div>
        {p.hasImage && <Toolbar aria-label="文件" items={[[...fileGroup(p), themeItem(p), settingsItem(p)], <ExportMenu key="export" {...p} />]} />}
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
          <EditTools {...p} />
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

function fileGroup(p: Props): ToolbarItem[] {
  return [
    { label: "关闭全部文件并返回主界面", icon: <ChevronLeft strokeWidth={2} />, onSelect: p.onBack },
    { label: p.shortcuts.hint("openImage", "打开文件"), icon: <Folder {...ICON} />, onSelect: p.onOpen },
  ];
}

function settingsItem(p: Props): ToolbarItem {
  return { label: `设置 (${MOD},)`, icon: <Settings {...ICON} />, onSelect: p.onSettings };
}

function themeItem(p: Props): ToolbarItem {
  return { label: themeTitle(p.theme), icon: <ThemeIcon theme={p.theme} />, onSelect: () => p.onTheme(THEME_NEXT[p.theme]) };
}

function Item({ title, kbd }: { title: string; kbd?: string }) {
  return (
    <span className="mi">
      <b>{title}</b>
      {kbd && <kbd>{kbd}</kbd>}
    </span>
  );
}

/** 导出: 当前文件, 批量 (with several files open), 智能压缩, in glisse's Menu. */
function ExportMenu(p: Props) {
  const items: MenuEntry[] = [
    {
      label: <Item title={p.isPdf ? "导出当前 PDF…" : "导出当前图片…"} kbd={p.shortcuts.label("exportCurrent")} />,
      icon: p.isPdf ? <FileText /> : <ImageIcon />,
      disabled: !p.canShare,
      onSelect: () => p.onExport(false),
    },
  ];
  if (p.multi)
    items.push({
      label: <Item title={p.batchCount ? `批量导出（${p.batchCount}）…` : "批量导出…"} />,
      icon: <Layers />,
      disabled: !p.canShare || !p.batchCount,
      onSelect: () => p.onExport(true),
    });
  items.push("separator", { label: <Item title="智能压缩…" />, icon: <Minimize2 />, onSelect: p.onCompress, disabled: !p.canShare });
  return <Menu className="export-menu" aria-label="导出" icon={<Share {...ICON} />} align="start" items={items} />;
}

/** 撤销 重做 清空 · 裁剪 识别 文字 翻译 对比. */
function EditTools(p: Props) {
  const busy = (active: boolean) => !p.canDetect && !active;
  const tools: ToolbarItem[] = [
    { label: "裁剪与旋转", icon: <Crop {...ICON} />, onSelect: p.onCrop, pressed: p.cropActive, disabled: !p.canShare && !p.cropActive },
    { label: p.shortcuts.hint("autoDetect", "自动打码"), icon: <Shield {...ICON} />, onSelect: p.onDetect, pressed: p.detectActive, disabled: busy(p.detectActive) },
  ];
  if (p.onOcr) tools.push({ label: p.shortcuts.hint("ocrText", "识别文字"), icon: <ScanText {...ICON} />, onSelect: p.onOcr, pressed: p.ocrActive, disabled: busy(p.ocrActive) });
  if (p.onTranslate)
    tools.push({ label: p.shortcuts.hint("translate", "原位翻译"), icon: <Languages {...ICON} />, onSelect: p.onTranslate, pressed: p.translateActive, disabled: busy(p.translateActive) });
  if (p.onPalette) tools.push({ label: p.shortcuts.hint("palette", "取色"), icon: <Pipette data-palette-toggle="" {...ICON} />, onSelect: p.onPalette, pressed: p.paletteActive, disabled: busy(p.paletteActive) });
  if (p.onPin) tools.push({ label: "贴图", icon: <Pin {...ICON} />, onSelect: p.onPin, disabled: !p.canShare });
  tools.push({ label: COMPARE, icon: <Eye {...ICON} fill={p.comparing ? "currentColor" : "none"} />, pressed: p.comparing });
  const held = (e: React.SyntheticEvent) => (e.target as Element).closest<HTMLElement>(`.lg-toolbar-item[aria-label="${CSS.escape(COMPARE)}"]`);
  return (
    <Toolbar
      aria-label="编辑"
      onKeyDown={(e) => {
        if (!held(e) || (e.key !== " " && e.key !== "Enter")) return;
        e.preventDefault();
        e.stopPropagation();
        if (!e.repeat) p.onCompare(true);
      }}
      onKeyUp={(e) => {
        if (held(e) && (e.key === " " || e.key === "Enter")) p.onCompare(false);
      }}
      onBlur={(e) => { if (held(e)) p.onCompare(false); }}
      onPointerDown={(e) => {
        const b = held(e);
        if (!b || e.button > 0) return;
        b.setPointerCapture(e.pointerId);
        p.onCompare(true);
      }}
      onPointerUp={(e) => held(e) && p.onCompare(false)}
      onPointerCancel={(e) => held(e) && p.onCompare(false)}
      onLostPointerCapture={(e) => held(e) && p.onCompare(false)}
      items={[
        [
          { label: p.shortcuts.hint("undo", "撤销"), icon: <Undo2 {...ICON} />, onSelect: p.onUndo, disabled: !p.canUndo },
          { label: p.shortcuts.hint("redo", "重做"), icon: <Redo2 {...ICON} />, onSelect: p.onRedo, disabled: !p.canRedo },
          { label: "清空打码和标注", icon: <RotateCcw {...ICON} />, onSelect: p.onClear, disabled: !p.canClear },
        ],
        tools,
      ]}
    />
  );
}

function ThemeIcon({ theme, size = 17, stroke = 1.75 }: { theme: ThemeMode; size?: number; stroke?: number }) {
  const props = { size, strokeWidth: stroke };
  return theme === "light" ? <Sun {...props} /> : theme === "dark" ? <MoonStar {...props} /> : <Contrast {...props} />;
}

function themeTitle(theme: ThemeMode) {
  return `外观：${THEME_TITLE[theme]}（点击切换为${THEME_TITLE[THEME_NEXT[theme]]}）`;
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

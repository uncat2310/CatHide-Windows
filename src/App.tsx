import { useCallback, useEffect, useRef, useState } from "react";
import { ControlPill } from "./components/ControlPill";
import { DropChoice } from "./components/DropChoice";
import { EmptyState } from "./components/EmptyState";
import { Filmstrip } from "./components/Filmstrip";
import { ConfirmDialog } from "./components/ConfirmDialog";
import { CropOverlay, CropPill, type CropDraft } from "./components/Crop";
import { SettingsDialog } from "./components/SettingsDialog";
import { SuggestionLayer, SuggestPill, type SuggestState } from "./components/Suggestions";
import { Glass } from "./components/Glass";
import { MaskTools } from "./components/MaskTools";
import { TooltipLayer } from "./components/Tooltip";
import type { MaskCompositor } from "./engine/mask";
import {
  dirOf,
  download,
  exportBaseName,
  extOf,
  formatOfPath,
  lastDir,
  lastFormat,
  rememberDir,
  rememberFormat,
  renderAndEncode,
  uniquePath,
  writeFile,
} from "./lib/export";
import type { Stroke } from "./lib/strokes";
import { aspectRatio, FULL_CROP, fittedCrop, rotateCropCW, rotatedSize, sameCrop, type AspectPreset } from "./lib/crop";
import { extractExif } from "./lib/exif";
import { canDetect, findSensitive, suggestionStroke } from "./lib/sensitive";
import { ACTIONS, matches, useShortcuts, type Action } from "./lib/shortcuts";
import { TitleBar, type TitleInfo } from "./components/TitleBar";
import { GlassEngine } from "./engine/engine";
import { EngineContext } from "./engine/EngineContext";
import { hasEdits, IMAGE_EXTENSIONS, loadClipboard, loadFiles, loadPaths, releaseItem, type ImageItem, type LoadResult } from "./lib/images";
import { BRUSH_STEP, DEFAULT_BRUSH, MAX_BRUSH, MIN_BRUSH, THEME_TITLE, type Effect, type Granularity, type ThemeMode, type Tool } from "./lib/model";
import { inTauri, isMac, translucentWindow } from "./lib/platform";

const THEME_KEY = "catHide.appearance";
const STRIP_EXIF_KEY = "catHide.stripExifOnExport";
/**
 * How much of the app background is painted over the Acrylic backdrop (1 = opaque): the home screen
 * lets the blurred desktop through more; with an image open the mat stays calmer behind it.
 */
const BACKDROP_ALPHA = { home: 0.5, image: 0.62 };

function readThemeMode(): ThemeMode {
  try {
    const v = localStorage.getItem(THEME_KEY);
    return v === "light" || v === "dark" ? v : "system";
  } catch {
    return "system";
  }
}

type Pending = { kind: "paths"; paths: string[] } | { kind: "files"; files: File[] };

export default function App() {
  const canvas = useRef<HTMLCanvasElement>(null);
  const overlay = useRef<HTMLDivElement>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  const [engine, setEngine] = useState<GlassEngine | null>(null);
  const [glError, setGlError] = useState<string | null>(null);

  const [images, setImages] = useState<ImageItem[]>([]);
  const [current, setCurrent] = useState(0);
  const [tool, setTool] = useState<Tool>("mosaic");
  const [effect, setEffect] = useState<Effect>("blur");
  const [granularity, setGranularity] = useState<Granularity>("medium");
  const [brushSize, setBrushSize] = useState(DEFAULT_BRUSH);
  const [theme, setTheme] = useState<ThemeMode>(readThemeMode);
  const [comparing, setComparing] = useState(false);
  const [dropping, setDropping] = useState(false);
  const [pending, setPending] = useState<Pending | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  // Zoomed in past "fit": the Dock folds into a "1/5" capsule until the user expands it.
  const [zoomedIn, setZoomedIn] = useState(false);
  const [dockCollapsed, setDockCollapsed] = useState(true);
  const [confirmHome, setConfirmHome] = useState(false);
  const [cropping, setCropping] = useState<CropDraft | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  // 自动识别: suggested boxes waiting for the user to confirm.
  const [suggest, setSuggest] = useState<SuggestState | null>(null);
  const [detecting, setDetecting] = useState(false);
  const shortcuts = useShortcuts();
  const [stripExif, setStripExifState] = useState(() => {
    try {
      return localStorage.getItem(STRIP_EXIF_KEY) !== "false";
    } catch {
      return true;
    }
  });
  const setStripExif = (v: boolean) => {
    setStripExifState(v);
    try {
      localStorage.setItem(STRIP_EXIF_KEY, String(v));
    } catch {
      /* this session only */
    }
  };
  const toastTimer = useRef(0);

  const hasImage = images.length > 0;
  const multi = images.length > 1;
  const item = hasImage ? images[Math.min(current, images.length - 1)] : null;

  const say = useCallback((msg: string) => {
    setToast(msg);
    clearTimeout(toastTimer.current);
    toastTimer.current = window.setTimeout(() => setToast(null), 2200);
  }, []);

  // ---- engine ----
  // The Windows window starts hidden (see lib.rs); show it once the first frame is on screen.
  useEffect(() => {
    if (!inTauri || (!engine && !glError)) return;
    const id = requestAnimationFrame(() =>
      requestAnimationFrame(() => void import("@tauri-apps/api/window").then(({ getCurrentWindow }) => getCurrentWindow().show())),
    );
    return () => cancelAnimationFrame(id);
  }, [engine, glError]);

  useEffect(() => {
    if (engine && translucentWindow) engine.backdropAlpha = hasImage ? BACKDROP_ALPHA.image : BACKDROP_ALPHA.home;
  }, [engine, hasImage]);

  useEffect(() => {
    document.documentElement.classList.add(isMac ? "platform-mac" : "platform-win");
    document.documentElement.classList.toggle("translucent", translucentWindow);
    try {
      const e = new GlassEngine(canvas.current!, overlay.current!);
      if (translucentWindow) e.backdropAlpha = BACKDROP_ALPHA.home;
      setEngine(e);
      return () => e.destroy();
    } catch (err) {
      setGlError(String(err));
    }
  }, []);

  const isCropping = !!cropping;
  useEffect(() => {
    engine?.setBottomInset(multi && !isCropping ? 162 : 74);
  }, [engine, multi, isCropping]);
  // The crop box needs the whole image on screen: glide back from a zoomed-in view.
  useEffect(() => {
    if (isCropping) engine?.fitSmoothly();
  }, [engine, isCropping]);

  useEffect(() => {
    if (!engine) return;
    return engine.onView(() => setZoomedIn(engine.isZoomedBeyondFit));
  }, [engine]);

  useEffect(() => {
    if (!zoomedIn) setDockCollapsed(true);
  }, [zoomedIn]);


  // ---- theme ----
  useEffect(() => {
    const root = document.documentElement;
    if (theme === "system") root.removeAttribute("data-theme");
    else root.setAttribute("data-theme", theme);
    // Acrylic follows the window theme, so keep the window on the app's own light/dark choice.
    if (translucentWindow) void import("@tauri-apps/api/window").then(({ getCurrentWindow }) => getCurrentWindow().setTheme(theme === "system" ? null : theme));
    try {
      localStorage.setItem(THEME_KEY, theme);
    } catch {
      /* storage unavailable: keep the choice for this session */
    }
  }, [theme]);

  // ---- loading ----
  const applyLoaded = useCallback(
    (r: LoadResult, append: boolean) => {
      if (r.failed.length) say(`有 ${r.failed.length} 个文件无法打开：${r.failed.slice(0, 2).join("、")}`);
      if (!r.items.length) return;
      setImages((prev) => {
        const base = append ? prev : [];
        if (!append && engine) prev.forEach((p) => releaseItem(engine.renderer, p));
        setCurrent(base.length);
        return [...base, ...r.items];
      });
      if (r.items.length > 1) say(`已导入 ${r.items.length} 张图片`);
      else if (append) say(`已添加：${r.items[0].name}`);
    },
    [engine, say],
  );

  const load = useCallback(
    async (src: Pending, append: boolean) => {
      if (!engine) return;
      const r = src.kind === "paths" ? await loadPaths(engine.renderer, src.paths) : await loadFiles(engine.renderer, src.files);
      applyLoaded(r, append);
    },
    [engine, applyLoaded],
  );

  /** New images from a drop: ask append/replace when something is already open (like the Mac app). */
  const incoming = useCallback(
    (src: Pending) => {
      if (images.length) setPending(src);
      else void load(src, false);
    },
    [images.length, load],
  );

  // Files the app was launched with ("Open with" in Explorer).
  const launched = useRef(false);
  useEffect(() => {
    if (!engine || !inTauri || launched.current) return;
    launched.current = true;
    void import("@tauri-apps/api/core").then(async ({ invoke }) => {
      const paths = await invoke<string[]>("launch_paths");
      if (paths.length) void load({ kind: "paths", paths }, false);
    });
  }, [engine, load]);

  const openImages = useCallback(async () => {
    if (!engine) return;
    if (!inTauri) {
      fileInput.current?.click();
      return;
    }
    const { open } = await import("@tauri-apps/plugin-dialog");
    const picked = await open({ multiple: true, title: "打开图片", filters: [{ name: "图片", extensions: IMAGE_EXTENSIONS }] });
    if (picked) void load({ kind: "paths", paths: Array.isArray(picked) ? picked : [picked] }, false);
  }, [engine, load]);

  const pasteClipboard = useCallback(async () => {
    if (!engine) return;
    const img = await loadClipboard(engine.renderer);
    if (img) applyLoaded({ items: [img], failed: [] }, hasImage);
    else say("剪贴板里没有图片");
  }, [engine, applyLoaded, hasImage, say]);

  const closeAll = useCallback(() => {
    if (engine) images.forEach((p) => releaseItem(engine.renderer, p));
    setImages([]);
    setCurrent(0);
    setConfirmHome(false);
  }, [images, engine]);

  // Like the Mac app: warn before throwing away edits that were never exported.
  const unsaved = images.filter((p) => hasEdits(p) && !p.exported).length;
  const closeToHome = useCallback(() => {
    if (unsaved > 0) setConfirmHome(true);
    else closeAll();
  }, [unsaved, closeAll]);

  const removeAt = useCallback(
    (i: number) => {
      setImages((prev) => {
        const gone = prev[i];
        if (gone && engine) releaseItem(engine.renderer, gone);
        const next = prev.filter((_, j) => j !== i);
        setCurrent((c) => Math.max(0, Math.min(c > i ? c - 1 : c, next.length - 1)));
        return next;
      });
    },
    [engine],
  );

  const select = useCallback((i: number) => setCurrent((c) => (i >= 0 && i < images.length ? i : c)), [images.length]);
  useEffect(() => {
    setCropping(null);
    setSuggest(null);
  }, [item?.id]);

  // ---- editing (MosaicDocumentState: commitStroke / undo / redo / clearAll) ----
  const compositor = useRef<MaskCompositor | null>(null);
  const editCurrent = useCallback(
    (f: (p: ImageItem) => Partial<ImageItem> | null) =>
      setImages((prev) =>
        prev.map((p, i) => {
          if (i !== Math.min(current, prev.length - 1)) return p;
          const patch = f(p);
          return patch ? { ...p, ...patch } : p;
        }),
      ),
    [current],
  );
  const commitStrokes = useCallback((strokes: Stroke[]) => editCurrent(() => ({ strokes, redo: [], exported: false })), [editCurrent]);
  /** How many strokes at the end of `list` form one step (a 自动识别 batch shares a group). */
  const stepSize = (list: Stroke[]) => {
    const g = list[list.length - 1]?.group;
    let n = list.length ? 1 : 0;
    while (g != null && n < list.length && list[list.length - 1 - n].group === g) n++;
    return n;
  };
  const undo = useCallback(
    () =>
      editCurrent((p) => {
        const n = stepSize(p.strokes);
        return n ? { strokes: p.strokes.slice(0, -n), redo: [...p.redo, ...p.strokes.slice(-n).reverse()], exported: false } : null;
      }),
    [editCurrent],
  );
  const redo = useCallback(
    () =>
      editCurrent((p) => {
        const n = stepSize(p.redo);
        return n ? { strokes: [...p.strokes, ...p.redo.slice(-n).reverse()], redo: p.redo.slice(0, -n), exported: false } : null;
      }),
    [editCurrent],
  );
  const clearAll = useCallback(() => {
    if (!item?.strokes.length) return;
    editCurrent(() => ({ strokes: [], redo: [], exported: false }));
    say("已清空所有打码");
  }, [item, editCurrent, say]);

  // ---- 自动识别: find sensitive text and codes, let the user pick, then mask them in one step ----
  const autoDetect = useCallback(async () => {
    const c = compositor.current;
    if (!item || !c || detecting) return;
    setComparing(false);
    setCropping(null);
    setDetecting(true);
    try {
      const list = await findSensitive(c, item);
      if (list.length) setSuggest({ itemId: item.id, list, off: new Set() });
      else say("没有找到手机号、地址、证件号等敏感信息");
    } catch (err) {
      say(`识别失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setDetecting(false);
    }
  }, [item, detecting, say]);
  const cancelSuggest = useCallback(() => setSuggest(null), []);
  const toggleSuggest = useCallback(
    (ids: number[], on: boolean) =>
      setSuggest((s) => {
        if (!s) return s;
        const off = new Set(s.off);
        ids.forEach((id) => (on ? off.delete(id) : off.add(id)));
        return { ...s, off };
      }),
    [],
  );
  const applySuggest = useCallback(() => {
    if (!suggest || !item || suggest.itemId !== item.id) return;
    const group = Date.now();
    const add = suggest.list.filter((s) => !suggest.off.has(s.id)).map((s) => suggestionStroke(s, item, effect, granularity, group));
    setSuggest(null);
    if (!add.length) return;
    commitStrokes([...item.strokes, ...add]);
    say(`已打码 ${add.length} 处，撤销一次即可全部还原`);
  }, [suggest, item, effect, granularity, commitStrokes, say]);

  // ---- crop & rotate (beginCrop / applyCrop / cancelCrop / rotateClockwiseInCrop) ----
  const beginCrop = useCallback(() => {
    if (!item) return;
    setComparing(false);
    setSuggest(null);
    setCropping({ rot: item.rotation, draft: item.crop, preset: "free" });
  }, [item]);
  const cancelCrop = useCallback(() => setCropping(null), []);
  const applyCrop = useCallback(() => {
    if (!cropping || !item) return;
    const changed = cropping.rot !== item.rotation || !sameCrop(cropping.draft, item.crop);
    if (changed) editCurrent(() => ({ rotation: cropping.rot, crop: cropping.draft, exported: false }));
    setCropping(null);
    say("已应用裁剪");
  }, [cropping, item, editCurrent, say]);
  const cropSize = item && cropping ? rotatedSize(item.texWidth, item.texHeight, cropping.rot) : ([1, 1] as const);
  const setCropPreset = useCallback(
    (preset: AspectPreset) =>
      setCropping((c) => {
        if (!c || !item) return c;
        const [rw, rh] = rotatedSize(item.texWidth, item.texHeight, c.rot);
        const r = aspectRatio(preset, rw, rh);
        return { ...c, preset, draft: r ? fittedCrop(FULL_CROP, r, rw, rh) : c.draft };
      }),
    [item],
  );
  const rotateInCrop = useCallback(() => setCropping((c) => c && { ...c, rot: ((c.rot + 1) % 4) as CropDraft["rot"], draft: rotateCropCW(c.draft), preset: "free" }), []);

  /** EXIF of the source file, when the user keeps metadata and the image came from disk. */
  const sourceExif = useCallback(
    async (p: ImageItem) => {
      if (stripExif || !p.path || !inTauri) return null;
      try {
        const { invoke } = await import("@tauri-apps/api/core");
        return extractExif(new Uint8Array(await invoke<ArrayBuffer>("read_image", { path: p.path })));
      } catch {
        return null;
      }
    },
    [stripExif],
  );

  const copyResult = useCallback(async () => {
    const c = compositor.current;
    if (!item || !c) return;
    try {
      const bytes = await renderAndEncode(c, item, "png");
      await navigator.clipboard.write([new ClipboardItem({ "image/png": new Blob([bytes as BlobPart], { type: "image/png" }) })]);
      say("已复制打码结果");
    } catch (err) {
      say(`复制失败：${String(err)}`);
    }
  }, [item, say]);

  // ---- export (exportImage / batchExportModified) ----
  const [busy, setBusy] = useState(false);
  const exportCurrent = useCallback(async () => {
    const c = compositor.current;
    if (!item || !c || busy) return;
    const fmt = lastFormat();
    let format = fmt;
    let path: string | null = null;
    if (inTauri) {
      const { save } = await import("@tauri-apps/plugin-dialog");
      const dir = lastDir(item);
      const name = `${exportBaseName(item)}.${extOf(fmt)}`;
      const png = { name: "PNG 图片（无损）", extensions: ["png"] };
      const jpg = { name: "JPEG 图片（较小体积）", extensions: ["jpg", "jpeg"] };
      path = await save({ title: "导出图片", defaultPath: dir ? `${dir}\\${name}` : name, filters: fmt === "jpeg" ? [jpg, png] : [png, jpg] });
      if (!path) return;
      format = formatOfPath(path);
      rememberFormat(format);
      rememberDir(dirOf(path));
    }
    setBusy(true);
    try {
      const bytes = await renderAndEncode(c, item, format, await sourceExif(item));
      if (path) await writeFile(path, bytes);
      else download(bytes, `${exportBaseName(item)}.${extOf(format)}`, format);
    } catch (err) {
      say(`导出失败：${String(err)}`);
      return;
    } finally {
      setBusy(false);
    }
    const id = item.id;
    const after = images.map((p) => (p.id === id ? { ...p, exported: true } : p));
    setImages(after);
    if (after.length > 1) {
      const n = after.length;
      const next = [...Array(n - 1)].map((_, k) => (current + 1 + k) % n).find((i) => !after[i].exported);
      if (next != null) {
        setCurrent(next);
        say(`已导出，已切换至下一张 (${next + 1}/${n})`);
      } else say("已导出（本批图片已全部完成）");
    } else say("已导出图片");
  }, [item, busy, images, current, say, sourceExif]);

  const exportBatch = useCallback(async () => {
    const c = compositor.current;
    if (!c || busy) return;
    const todo = images.filter(hasEdits);
    if (!todo.length) {
      say("当前没有已打码或编辑过的图片");
      return;
    }
    const format = lastFormat();
    let dir: string | null = null;
    if (inTauri) {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const picked = await open({ directory: true, title: `选择导出文件夹（${todo.length} 张已打码图片）`, defaultPath: lastDir(item ?? undefined) ?? undefined });
      if (!picked || Array.isArray(picked)) return;
      dir = picked;
      rememberDir(dir);
    }
    setBusy(true);
    const done = new Set<string>();
    try {
      for (const p of todo) {
        const bytes = await renderAndEncode(c, p, format, await sourceExif(p));
        if (dir) await writeFile(await uniquePath(dir, exportBaseName(p), extOf(format)), bytes);
        else download(bytes, `${exportBaseName(p)}.${extOf(format)}`, format);
        done.add(p.id);
      }
    } catch (err) {
      say(`导出中断：${String(err)}`);
    } finally {
      setBusy(false);
      setImages((prev) => prev.map((p) => (done.has(p.id) ? { ...p, exported: true } : p)));
    }
    if (done.size === todo.length) say(`已批量导出 ${done.size} 张图片`);
  }, [images, item, busy, say, sourceExif]);

  // ---- drag & drop ----
  useEffect(() => {
    if (!engine) return;
    if (inTauri) {
      let unlisten: (() => void) | undefined;
      let cancelled = false;
      import("@tauri-apps/api/webview").then(({ getCurrentWebview }) =>
        getCurrentWebview()
          .onDragDropEvent((e) => {
            const p = e.payload;
            if (p.type === "enter" || p.type === "over") setDropping(true);
            else if (p.type === "leave") setDropping(false);
            else if (p.type === "drop") {
              setDropping(false);
              if (p.paths.length) incoming({ kind: "paths", paths: p.paths });
            }
          })
          .then((u) => (cancelled ? u() : (unlisten = u))),
      );
      return () => {
        cancelled = true;
        unlisten?.();
      };
    }
    let depth = 0;
    const enter = (e: DragEvent) => {
      e.preventDefault();
      depth++;
      setDropping(true);
    };
    const over = (e: DragEvent) => e.preventDefault();
    const leave = () => {
      if (--depth <= 0) {
        depth = 0;
        setDropping(false);
      }
    };
    const drop = (e: DragEvent) => {
      e.preventDefault();
      depth = 0;
      setDropping(false);
      const files = Array.from(e.dataTransfer?.files ?? []);
      if (files.length) incoming({ kind: "files", files });
    };
    window.addEventListener("dragenter", enter);
    window.addEventListener("dragover", over);
    window.addEventListener("dragleave", leave);
    window.addEventListener("drop", drop);
    return () => {
      window.removeEventListener("dragenter", enter);
      window.removeEventListener("dragover", over);
      window.removeEventListener("dragleave", leave);
      window.removeEventListener("drop", drop);
    };
  }, [engine, incoming]);

  // ---- keyboard: customisable shortcuts (Settings → 快捷键); Ctrl+, opens settings ----
  useEffect(() => {
    if (!engine) return;
    const keydown = (e: KeyboardEvent) => {
      if (settingsOpen || e.defaultPrevented || (e.target as HTMLElement)?.closest?.("input, textarea")) return;
      if ((e.ctrlKey || e.metaKey) && e.key === ",") {
        e.preventDefault();
        setSettingsOpen(true);
        return;
      }
      if (suggest) {
        if (e.key === "Enter") applySuggest();
        else if (e.key === "Escape" || matches(e, shortcuts.combo("autoDetect"))) cancelSuggest();
        else return;
        e.preventDefault();
        return;
      }
      if (cropping) {
        if (e.key === "Enter") applyCrop();
        else if (e.key === "Escape" || matches(e, shortcuts.combo("toggleCrop"))) cancelCrop();
        else return;
        e.preventDefault();
        return;
      }
      if (hasImage && e.key === "\\") {
        e.preventDefault();
        setComparing(true);
        return;
      }
      const handlers: Partial<Record<Action, () => void>> = {
        openImage: openImages,
        pasteImage: () => void pasteClipboard(),
        ...(hasImage && {
          toolMosaic: () => setTool("mosaic"),
          toolRectangle: () => setTool("rectangle"),
          toolEraser: () => setTool("eraser"),
          toggleCrop: beginCrop,
          autoDetect: () => void autoDetect(),
          brushSmaller: () => setBrushSize((v) => Math.max(MIN_BRUSH, v - BRUSH_STEP)),
          brushLarger: () => setBrushSize((v) => Math.min(MAX_BRUSH, v + BRUSH_STEP)),
          removeCurrentImage: () => multi && removeAt(current),
          closeToHome,
          exportCurrent: () => void exportCurrent(),
          batchExport: () => void exportBatch(),
          undo,
          redo,
          clearAll,
          copyResult: () => void copyResult(),
          previousImage: () => select(current - 1),
          nextImage: () => select(current + 1),
          zoomIn: () => engine.zoomIn(),
          zoomOut: () => engine.zoomOut(),
          zoomFit: () => engine.fit(),
          zoomActual: () => engine.zoomAt(1),
        }),
      };
      for (const a of ACTIONS) {
        const run = handlers[a.id];
        if (run && matches(e, shortcuts.combo(a.id))) {
          e.preventDefault();
          run();
          return;
        }
      }
    };
    const keyup = (e: KeyboardEvent) => e.key === "\\" && setComparing(false);
    window.addEventListener("keydown", keydown);
    window.addEventListener("keyup", keyup);
    return () => {
      window.removeEventListener("keydown", keydown);
      window.removeEventListener("keyup", keyup);
    };
  }, [engine, hasImage, multi, current, cropping, suggest, applySuggest, cancelSuggest, autoDetect, settingsOpen, shortcuts, openImages, pasteClipboard, closeToHome, select, removeAt, exportCurrent, exportBatch, undo, redo, clearAll, copyResult, beginCrop, applyCrop, cancelCrop]);

  const title: TitleInfo | null = item
    ? { name: item.name, ext: item.ext, dims: `${item.width} × ${item.height}`, position: multi ? `${current + 1}/${images.length}` : null }
    : null;

  return (
    <>
      <canvas ref={canvas} className="stage" aria-hidden="true" />
      <div ref={overlay} className={settingsOpen || confirmHome || pending ? "ui modal" : "ui"}>
        {glError && (
          <div className="fatal" role="alert">
            无法启动显卡渲染（WebGL2）。请更新显卡驱动或 WebView2 运行时后重试。
            <small>{glError}</small>
          </div>
        )}
        {engine && (
          <EngineContext.Provider value={engine}>
            <TitleBar
              hasImage={hasImage}
              title={title}
              multi={multi}
              theme={theme}
              canUndo={!cropping && !!item?.strokes.length}
              canRedo={!cropping && !!item?.redo.length}
              cropActive={!!cropping || (!!item && (item.rotation !== 0 || !sameCrop(item.crop, FULL_CROP)))}
              sc={shortcuts.label}
              onSettings={() => setSettingsOpen(true)}
              comparing={comparing}
              onBack={closeToHome}
              onOpen={openImages}
              onExport={(batch) => void (batch ? exportBatch() : exportCurrent())}
              onUndo={undo}
              onRedo={redo}
              onClear={clearAll}
              onCrop={cropping ? cancelCrop : beginCrop}
              canDetect={canDetect && !detecting}
              detectActive={!!suggest || detecting}
              onDetect={suggest ? cancelSuggest : () => void autoDetect()}
              onCompare={setComparing}
              onTheme={(t) => {
                setTheme(t);
                say(`外观：${THEME_TITLE[t]}`);
              }}
              onRename={(stem) => editCurrent(() => ({ name: stem, customName: true }))}
            />

            <MaskTools
              item={item}
              tool={tool}
              effect={effect}
              granularity={granularity}
              brushSize={brushSize}
              comparing={comparing}
              rot={cropping ? cropping.rot : (item?.rotation ?? 0)}
              crop={cropping ? FULL_CROP : (item?.crop ?? FULL_CROP)}
              disabled={!!cropping || !!suggest}
              onCommit={commitStrokes}
              compositorRef={compositor}
            />

            {suggest && item && (
              <SuggestionLayer
                state={suggest}
                item={item}
                effect={effect}
                granularity={granularity}
                compositorRef={compositor}
                onToggle={toggleSuggest}
              />
            )}

            {cropping && item && (
              <CropOverlay
                crop={cropping.draft}
                rw={cropSize[0]}
                rh={cropSize[1]}
                ratio={aspectRatio(cropping.preset, cropSize[0], cropSize[1])}
                onChange={(draft) => setCropping((c) => c && { ...c, draft })}
              />
            )}

            {!hasImage && <EmptyState dropping={dropping} onOpen={openImages} onPaste={pasteClipboard} />}

            <div className={multi ? "bottom with-strip" : hasImage ? "bottom" : "bottom empty"}>
              {toast && (
                <Glass className="toast" role="status">
                  {toast}
                </Glass>
              )}
              {hasImage && cropping && (
                <CropPill
                  draft={cropping}
                  onPreset={setCropPreset}
                  onRotate={rotateInCrop}
                  onReset={() => setCropping((c) => c && { ...c, draft: FULL_CROP, preset: "free" })}
                  onCancel={cancelCrop}
                  onApply={applyCrop}
                />
              )}
              {hasImage && suggest && (
                <SuggestPill
                  state={suggest}
                  effect={effect}
                  onEffect={setEffect}
                  onToggle={toggleSuggest}
                  onCancel={cancelSuggest}
                  onApply={applySuggest}
                />
              )}
              {hasImage && !cropping && !suggest && (
                <ControlPill
                  tool={tool}
                  effect={effect}
                  granularity={granularity}
                  brushSize={brushSize}
                  onTool={setTool}
                  onEffect={setEffect}
                  onGranularity={setGranularity}
                  onBrushSize={setBrushSize}
                />
              )}
              {multi && !cropping && (
                <Filmstrip
                  images={images}
                  current={current}
                  collapsed={zoomedIn && dockCollapsed}
                  collapsible={zoomedIn}
                  onCollapse={setDockCollapsed}
                  onSelect={select}
                  onRemove={removeAt}
                  onAdd={openImages}
                />
              )}
            </div>

            {confirmHome && (
              <ConfirmDialog
                title={`还有 ${unsaved} 张已编辑图片未导出`}
                message="返回主界面后，未导出的打码修改将会丢失。"
                confirmLabel="仍然返回"
                danger
                onConfirm={closeAll}
                onCancel={() => setConfirmHome(false)}
              />
            )}
            {(busy || detecting) && (
              <div className="busy" aria-live="polite">
                {detecting ? "正在识别敏感信息…" : "正在导出…"}
              </div>
            )}
            {settingsOpen && <SettingsDialog shortcuts={shortcuts} stripExif={stripExif} onStripExif={setStripExif} onClose={() => setSettingsOpen(false)} />}

            {pending && (
              <DropChoice
                count={pending.kind === "paths" ? pending.paths.length : pending.files.length}
                onAppend={() => {
                  void load(pending, true);
                  setPending(null);
                }}
                onReplace={() => {
                  void load(pending, false);
                  setPending(null);
                }}
                onCancel={() => setPending(null)}
              />
            )}
          </EngineContext.Provider>
        )}
      </div>
      {dropping && <div className={hasImage ? "droplay" : "droplay home"} aria-hidden="true" />}
      <TooltipLayer />
      <input
        ref={fileInput}
        type="file"
        accept="image/*"
        multiple
        hidden
        onChange={(e) => {
          const files = Array.from(e.target.files ?? []);
          e.target.value = "";
          if (files.length) void load({ kind: "files", files }, false);
        }}
      />
    </>
  );
}

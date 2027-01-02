import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ArrowDownToLine, X } from "lucide-react";
import { ControlPill } from "./components/ControlPill";
import { DropChoice } from "./components/DropChoice";
import { EmptyState } from "./components/EmptyState";
import { Filmstrip, type DockTile } from "./components/Filmstrip";
import { ConfirmDialog } from "./components/ConfirmDialog";
import { CropOverlay, CropPill, type CropDraft } from "./components/Crop";
import { SettingsDialog } from "./components/SettingsDialog";
import { SuggestionLayer, SuggestPill, type SuggestState } from "./components/Suggestions";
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
  outputSize,
  canUseSourcePixels,
  encodeSourceCrop,
  encodePlainPage,
  renderAndEncode,
  renderOutput,
  readOutput,
  uniquePath,
  writeFile,
  writePdf,
} from "./lib/export";
import type { Stroke } from "./lib/strokes";
import { decodeCapture, originalCapture } from "./lib/capture";
import { formatBytes, formatExt, type CompressResult } from "./lib/compress";
import { SmartCompressDialog } from "./components/SmartCompressDialog";
import { Palette } from "./components/Palette";
import { TranslatePanel, type TranslateView } from "./components/TranslatePanel";
import { shouldWelcome, WelcomeDialog } from "./components/WelcomeDialog";
import { translatePage } from "./lib/translatePage";
import { codeOfTarget, translateOverlay, translatePixels, type TargetLang } from "./lib/translate";
import { decodePatches, fitAll, fontFor, releasePatches, requireTranslation, setLive, translatedText, TranslationJobs, type Block, type InPlace } from "./lib/inplace";
import { InPlaceBar, TranslationLayer } from "./components/TranslationLayer";
import { clearMarks, commitCrop, commitMarks, hasStep, step } from "./lib/history";
import { aspectRatio, cropPage, pixelCrop, FULL_CROP, fittedCrop, rotateCropCW, rotatedSize, sameCrop, type AspectPreset } from "./lib/crop";
import { extractExif } from "./lib/exif";
import { canDetect, findSensitive } from "./lib/detection";
import { scanRemaining, suggestionStroke } from "./lib/sensitive";
import { ACTIONS, matches, editorShortcuts, type Action } from "./lib/shortcuts";
import { useAppPrefs } from "./lib/appPrefs";
import { TitleBar, type TitleInfo } from "./components/TitleBar";
import type { View } from "./engine/types";
import { GlassEngine } from "./engine/engine";
import { EngineContext } from "./engine/EngineContext";
import { hasEdits, loadClipboard, stampedName, loadFiles, loadPaths, loadPdf, OPEN_EXTENSIONS, itemTexture, pageThumb, releaseItem, type ImageItem, type LoadResult } from "./lib/images";
import { closePdf, PdfPasswordError } from "./lib/pdf";
import { PasswordDialog } from "./components/PasswordDialog";
import { INK_COLORS, THEME_TITLE, residentImages, type Effect, type Granularity, type InkColor, type ThemeMode, type Tool } from "./lib/model";
import { useInk } from "./lib/useInk";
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

/** A setting kept in localStorage (the ink colour and width are remembered, as on the Mac). */
function useStoredState<T extends string>(key: string, fallback: T, valid: (v: string) => boolean): [T, (v: T) => void] {
  const [value, setValue] = useState<T>(() => {
    try {
      const v = localStorage.getItem(key);
      return v && valid(v) ? (v as T) : fallback;
    } catch {
      return fallback;
    }
  });
  const set = useCallback(
    (v: T) => {
      setValue(v);
      try {
        localStorage.setItem(key, v);
      } catch {
        /* storage unavailable */
      }
    },
    [key],
  );
  return [value, set];
}

/** Read one atomic PNG + marks packet. A malformed packet must never silently lose redactions. */
async function takeCapture(): Promise<{ src: Pending; strokes: Stroke[]; scroll: boolean } | null> {
  const { invoke } = await import("@tauri-apps/api/core");
  const packet = await invoke<ArrayBuffer>("take_capture");
  if (!packet.byteLength) return null;
  const { png, strokes, scroll } = decodeCapture(packet);
  return { src: { kind: "files", files: [new File([png], stampedName(scroll ? "长截图" : "截图"), { type: "image/png" })] }, strokes, scroll };
}

/** Arrow keys → pan direction (where the view travels on the picture). */
const ARROWS: Record<string, [number, number]> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };

export default function App() {
  const canvas = useRef<HTMLCanvasElement>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  const [engine, setEngine] = useState<GlassEngine | null>(null);
  const [glError, setGlError] = useState<string | null>(null);

  const [images, setImages] = useState<ImageItem[]>([]);
  const [current, setCurrent] = useState(0);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const closePalette = useCallback(() => setPaletteOpen(false), []);
  const [tool, setTool] = useState<Tool>("mosaic");
  const [effect, setEffect] = useState<Effect>("blur");
  const [granularity, setGranularity] = useState<Granularity>("medium");
  const [inkColor, setInkColor] = useStoredState<InkColor>("catHide.inkColor", "red", (v) => INK_COLORS.some((c) => c.id === v) || (typeof v === "string" && /^#[0-9a-f]{6}$/i.test(v)));
  const [theme, setTheme] = useState<ThemeMode>(readThemeMode);
  const [comparing, setComparing] = useState(false);
  const [dropping, setDropping] = useState(false);
  const [pending, setPending] = useState<Pending | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  // Zoomed in past "fit": the Dock folds into a "1/5" capsule until the user expands it.
  const [zoomedIn, setZoomedIn] = useState(false);
  const [dockCollapsed, setDockCollapsed] = useState(true);
  const [confirmHome, setConfirmHome] = useState(false);
  const [confirmQuit, setConfirmQuit] = useState(false);
  const [cropping, setCropping] = useState<CropDraft | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  /** First start: the welcome page (also reachable from settings). */
  const [welcomeOpen, setWelcomeOpen] = useState(() => inTauri && shouldWelcome());
  /** Section to show when settings open from the "new version" banner. */
  const [settingsFocus, setSettingsFocus] = useState<"update" | null>(null);
  const openSettings = useCallback((focus: "update" | null = null) => {
    setSettingsFocus(focus);
    setSettingsOpen(true);
  }, []);
  /** A newer release found by the automatic check (banner until dismissed). */
  const [newVersion, setNewVersion] = useState<string | null>(null);
  useEffect(() => {
    if (!inTauri) return;
    let gone = false;
    const offs: (() => void)[] = [];
    void import("@tauri-apps/api/core").then(({ invoke }) =>
      invoke<{ release: { version: string } | null }>("update_pending").then((c) => !gone && c.release && setNewVersion(c.release.version), () => undefined),
    );
    const takeAction = async () => {
      const { invoke } = await import("@tauri-apps/api/core");
      if (gone) return;
      const action = await invoke<number>("take_open_settings");
      if (!gone && action) openSettings(action === 2 ? "update" : null);
    };
    void import("@tauri-apps/api/event").then(({ listen }) =>
      Promise.all([
        listen<{ version: string }>("update-available", (e) => setNewVersion(e.payload.version)),
        listen("show-settings", takeAction),
      ]).then((us) => {
        if (gone) return us.forEach(u => u());
        offs.push(...us);
        void takeAction();
      }),
    );
    return () => {
      gone = true;
      offs.forEach((u) => u());
    };
  }, [openSettings]);
  const [compressOpen, setCompressOpen] = useState(false);
  // 自动识别: suggested boxes waiting for the user to confirm.
  const [suggest, setSuggest] = useState<SuggestState | null>(null);
  /** PDFs waiting for a password, and whether they join the open list. */
  const [locked, setLocked] = useState<{ paths: string[]; append: boolean; error?: string } | null>(null);
  const prefs = useAppPrefs(true);
  const shortcuts = useMemo(() => editorShortcuts(prefs.snipKeys), [prefs.snipKeys]);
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
  const curIndex = Math.min(current, images.length - 1);
  const item = hasImage ? images[curIndex] : null;
  const { inkWidth, widthFor, setInkWidth, curved, setCurved } = useInk(tool, item?.width, item?.height);
  const imagesRef = useRef(images);
  imagesRef.current = images;

  // The list as the Dock shows it: each image is an entry, a PDF's pages form one entry.
  const entries = useMemo(() => {
    const out: { start: number; end: number; docId?: string }[] = [];
    images.forEach((p, i) => {
      const last = out[out.length - 1];
      if (p.doc && last?.docId === p.doc.id) last.end = i + 1;
      else out.push({ start: i, end: i + 1, docId: p.doc?.id });
    });
    return out;
  }, [images]);
  const entryIndex = useMemo(() => Math.max(0, entries.findIndex(e => curIndex >= e.start && curIndex < e.end)), [entries, curIndex]);
  const entry = entries[entryIndex];
  const multi = entries.length > 1;
  /** The Dock shows once there is more than one image or page. */
  const showDock = images.length > 1;
  // The Dock shows every image and every PDF page; a PDF's pages are set off by dividers.
  const tiles = useMemo<DockTile[]>(() => {
    // Display output page numbers after removal. The original document index is for decoding only.
    let page = 0;
    return images.map((p, i) => {
      const groupStart = i > 0 && images[i - 1].doc?.id !== p.doc?.id;
      if (groupStart) page = 0;
      return {
        key: p.id,
        thumb: p.thumb,
        label: `${p.name}${p.ext ? "." + p.ext : ""}`,
        page: p.doc ? ++page : undefined,
        groupStart,
        edited: hasEdits(p),
        exported: p.exported,
      };
    });
  }, [images]);
  const thumbing = useRef(new Set<string>());
  const needThumbs = useCallback(
    (indices: number[]) => {
      for (const i of indices) {
        const p = imagesRef.current[i];
        if (!p?.doc || p.thumb || thumbing.current.has(p.id)) continue;
        thumbing.current.add(p.id);
        pageThumb(p)
          .then((thumb) => {
            if (!imagesRef.current.some((q) => q.id === p.id)) return URL.revokeObjectURL(thumb);
            setImages((prev) => prev.map((q) => (q.id === p.id ? { ...q, thumb } : q)));
          })
          .catch(() => {})
          .finally(() => thumbing.current.delete(p.id));
      }
    },
    [],
  );

  /** Long work in progress (export, recognising pages): its label, shown at the top. */
  const [busy, setBusy] = useState<string | null>(null);
  const cancelBusy = useRef(false);
  const recognizing = useRef(false);
  const say = useCallback((msg: string, duration = 2200) => {
    setToast(msg);
    clearTimeout(toastTimer.current);
    toastTimer.current = window.setTimeout(() => setToast(null), duration);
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
      const e = new GlassEngine(canvas.current!);
      if (translucentWindow) e.backdropAlpha = BACKDROP_ALPHA.home;
      setEngine(e);
      return () => e.destroy();
    } catch (err) {
      setGlError(String(err));
    }
  }, []);

  const isCropping = !!cropping;
  const [readingPage, setReadingPage] = useState(false);
  useEffect(() => {
    engine?.setBottomInset(showDock && !isCropping ? 162 : 74);
  }, [engine, showDock, isCropping]);
  const beforeCrop = useRef<View | null>(null);
  const restoreCropView = useRef(false);
  // Preserve the reading position on long pages. Cancel also restores zoom and pan.
  useEffect(() => {
    if (isCropping) {
      if (!engine?.isLong()) engine?.fitSmoothly();
    } else if (restoreCropView.current && beforeCrop.current) {
      engine?.restoreView(beforeCrop.current);
      restoreCropView.current = false;
    }
  }, [engine, isCropping]);

  useEffect(() => {
    if (!engine) return;
    return engine.onView(() => {
      setZoomedIn(engine.isZoomedBeyondFit);
      setReadingPage(engine.isLong());
    });
  }, [engine]);

  useEffect(() => {
    if (!zoomedIn) setDockCollapsed(true);
  }, [zoomedIn]);


  // ---- theme ----
  useEffect(() => {
    const root = document.documentElement;
    if (theme === "system") root.removeAttribute("data-theme");
    else root.setAttribute("data-theme", theme);
    // The screenshot toolbar and other native windows follow it too.
    if (inTauri) void import("@tauri-apps/api/core").then(({ invoke }) => invoke("set_ui_theme", { theme }).catch(() => undefined));
    // Acrylic follows the window theme, so keep the window on the app's own light/dark choice.
    // Set on the Rust side, which keeps the frosted look afterwards (set_window_theme).
    if (translucentWindow) void import("@tauri-apps/api/core").then(({ invoke }) => invoke("set_window_theme", { theme: theme === "system" ? null : theme }).catch(() => undefined));
    try {
      localStorage.setItem(THEME_KEY, theme);
    } catch {
      /* storage unavailable: keep the choice for this session */
    }
  }, [theme]);

  // ---- loading ----
  const applyLoaded = useCallback(
    (r: LoadResult, append: boolean) => {
      if (r.failed.length) say(`有 ${r.failed.length} 个文件无法打开：${r.failed.slice(0, 2).join("、")}`, 5000);
      if (r.locked?.length) setLocked({ paths: r.locked, append: append || r.items.length > 0 });
      if (!r.items.length) return;
      setImages((prev) => {
        const base = append ? prev : [];
        if (!append && engine) prev.forEach((p) => releaseItem(engine.renderer, p));
        setCurrent(base.length);
        return [...base, ...r.items];
      });
      if (r.failed.length) return;
      const docs = new Set(r.items.map((p) => p.doc?.id).filter(Boolean)).size;
      const pics = r.items.filter((p) => !p.doc).length;
      if (docs) say(`已导入 ${[pics && `${pics} 张图片`, `${docs} 个 PDF（${r.items.length - pics} 页）`].filter(Boolean).join("、")}`);
      else if (r.items.length > 1) say(`已导入 ${r.items.length} 张图片`);
      else if (r.items[0].capture && !r.items[0].scrollCapture && (r.items[0].texWidth !== r.items[0].width || r.items[0].texHeight !== r.items[0].height))
        say("超大截图，添加打码或标注后可能缩小");
      else if (append) say(`已添加：${r.items[0].name}`);
    },
    [engine, say],
  );

  const load = useCallback(
    async (src: Pending, append: boolean, strokes?: Stroke[], scrollCapture = false) => {
      if (!engine) return;
      const r = src.kind === "paths" ? await loadPaths(engine.renderer, src.paths) : await loadFiles(engine.renderer, src.files);
      if (strokes && r.items[0]) {
        r.items[0] = { ...r.items[0], capture: true, scrollCapture, strokes };
        for (let i = strokes.length - 1; i >= 0; i--) {
          if (strokes[i].tool !== "mosaic") continue;
          setEffect(strokes[i].effect);
          setGranularity(strokes[i].granularity);
          break;
        }
      }
      applyLoaded(r, append);
    },
    [engine, applyLoaded],
  );

  const unlock = useCallback(
    async (password: string) => {
      if (!engine || !locked) return;
      const [path, ...rest] = locked.paths;
      try {
        const items = await loadPdf(engine.renderer, path, password);
        applyLoaded({ items, failed: [] }, locked.append);
        setLocked(rest.length ? { paths: rest, append: true } : null);
      } catch (err) {
        if (err instanceof PdfPasswordError) setLocked({ ...locked, error: "密码不正确，请重新输入" });
        else {
          say(`无法打开：${String(err)}`);
          setLocked(rest.length ? { ...locked, paths: rest, error: undefined } : null);
        }
      }
    },
    [engine, locked, applyLoaded, say],
  );

  /** New images from a drop: ask append/replace when something is already open (like the Mac app). */
  const incoming = useCallback(
    (src: Pending) => {
      if (images.length) setPending(src);
      else void load(src, false);
    },
    [images.length, load],
  );

  // Subscribe before draining, including on a cold start. Serialize imports so a slow decode
  // cannot reorder shots or replace one with a launch file that finished loading later.
  useEffect(() => {
    if (!engine || !inTauri) return;
    let cancelled = false;
    let off: (() => void) | undefined;
    let pending = Promise.resolve();
    const failed = (err: unknown) => say("导入失败：" + String(err));
    const drain = () => {
      pending = pending.then(async () => {
        while (!cancelled) {
          const shot = await takeCapture();
          if (!shot) break;
          await load(shot.src, true, shot.strokes, shot.scroll);
        }
      }).catch(failed);
    };
    void import("@tauri-apps/api/event").then(async ({ listen }) => {
      const stop = await listen("capture-ready", drain);
      if (cancelled) return stop();
      off = stop;
      pending = pending.then(async () => {
        const { invoke } = await import("@tauri-apps/api/core");
        const paths = await invoke<string[]>("launch_paths");
        if (paths.length) await load({ kind: "paths", paths }, true);
      }).catch(failed);
      drain();
    }).catch(failed);
    return () => {
      cancelled = true;
      off?.();
    };
  }, [engine, load, say]);

  const openImages = useCallback(async () => {
    if (!engine) return;
    if (!inTauri) {
      fileInput.current?.click();
      return;
    }
    const { open } = await import("@tauri-apps/plugin-dialog");
    const picked = await open({ multiple: true, title: "打开文件", filters: [{ name: "图片或 PDF", extensions: OPEN_EXTENSIONS }] });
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
  const unsaved = entries.filter((e) => images.slice(e.start, e.end).some((p) => hasEdits(p) && !p.exported)).length;
  // Tell the Rust side what is open: closing the window then only hides it while images are
  // open (as on the Mac), and 退出 from the tray asks first when edits are unexported.
  useEffect(() => {
    if (!inTauri) return;
    void import("@tauri-apps/api/core").then(({ invoke }) => invoke("report_work", { images: images.length > 0, unexported: unsaved }));
  }, [images.length, unsaved]);
  useEffect(() => {
    if (!inTauri) return;
    let off: (() => void) | undefined;
    let gone = false;
    void import("@tauri-apps/api/event").then(({ listen }) =>
      listen("quit-requested", () => setConfirmQuit(true)).then((u) => (gone ? u() : (off = u))),
    );
    return () => {
      gone = true;
      off?.();
    };
  }, []);
  const quitNow = useCallback(() => void import("@tauri-apps/api/core").then(({ invoke }) => invoke("quit_app")), []);

  const closeToHome = useCallback(() => {
    if (unsaved > 0) setConfirmHome(true);
    else closeAll();
  }, [unsaved, closeAll]);

  /** Remove list items [start, end): an image, a PDF page, or a whole PDF. */
  const removeRange = useCallback(
    (start: number, end = start + 1) => {
      const prev = imagesRef.current;
      if (engine) prev.slice(start, end).forEach((p) => releaseItem(engine.renderer, p));
      const next = prev.filter((_, j) => j < start || j >= end);
      setImages(next);
      setCurrent((c) => Math.max(0, Math.min(c >= end ? c - (end - start) : c >= start ? start : c, next.length - 1)));
    },
    [engine],
  );

  const select = useCallback((i: number) => setCurrent((c) => (i >= 0 && i < images.length ? i : c)), [images.length]);
  const goToPage = useCallback((i: number) => entry && select(entry.start + Math.max(0, Math.min(i, entry.end - entry.start - 1))), [entry, select]);

  // ---- GPU memory ----
  // While the window is hidden (closed to the tray) or minimised, nothing stays on the GPU: the
  // images keep their encoded source and edits, and the one on screen reloads on return.
  const [asleep, setAsleep] = useState(false);
  useEffect(() => {
    let t = 0;
    let hiddenToTray = false;
    const update = () => {
      clearTimeout(t);
      if (hiddenToTray || document.visibilityState === "hidden") t = window.setTimeout(() => setAsleep(true), 1500);
      else setAsleep(false);
    };
    document.addEventListener("visibilitychange", update);
    const offs: (() => void)[] = [];
    let gone = false;
    if (inTauri) {
      void import("@tauri-apps/api/event").then(({ listen }) =>
        Promise.all([
          listen("window-hidden", () => ((hiddenToTray = true), update())),
          listen("window-shown", () => ((hiddenToTray = false), update())),
        ]).then((us) => (gone ? us.forEach((u) => u()) : offs.push(...us))),
      );
    }
    return () => {
      gone = true;
      clearTimeout(t);
      document.removeEventListener("visibilitychange", update);
      offs.forEach((u) => u());
    };
  }, []);
  const rendering = useRef(new Map<string, AbortController>());
  useEffect(() => {
    const jobs = rendering.current;
    return () => {
      jobs.forEach((job) => job.abort());
      jobs.clear();
    };
  }, [engine]);
  useEffect(() => {
    if (!engine) return;
    const keep = residentImages(images, asleep ? -1 : curIndex);
    const jobs = rendering.current;
    for (const [id, job] of jobs) {
      if (keep.has(id)) continue;
      job.abort();
      jobs.delete(id);
    }
    let evicted = false;
    for (const p of images) {
      if (!p.tex || keep.has(p.id)) continue;
      engine.renderer.deleteTexture(p.tex);
      evicted = true;
    }
    if (evicted) setImages((prev) => prev.map((p) => p.tex && !keep.has(p.id) ? { ...p, tex: null } : p));
    for (const p of [images[curIndex], images[curIndex + 1]]) {
      if (!p || p.tex || !keep.has(p.id) || jobs.has(p.id)) continue;
      const job = new AbortController();
      jobs.set(p.id, job);
      itemTexture(engine.renderer, p, job.signal)
        .then((tex) => {
          if (job.signal.aborted || !imagesRef.current.some((q) => q.id === p.id && !q.tex)) return engine.renderer.deleteTexture(tex);
          setImages((prev) => prev.map((q) => (q.id === p.id ? { ...q, tex } : q)));
        })
        .catch((err) => { if (!job.signal.aborted) say(String(err)); })
        .finally(() => { if (jobs.get(p.id) === job) jobs.delete(p.id); });
    }
  }, [engine, images, curIndex, say, asleep]);
  // A PDF with no pages left in the list: close it.
  const openDocs = useRef(new Map<string, number>());
  useEffect(() => {
    const live = new Set(images.map((p) => p.doc?.id));
    images.forEach((p) => p.doc && openDocs.current.set(p.doc.id, p.doc.pdf));
    for (const [id, pdf] of openDocs.current)
      if (!live.has(id)) {
        closePdf(pdf);
        openDocs.current.delete(id);
      }
  }, [images]);

  /** Run `f` with the item's pixels on the GPU, loading them just for it when needed. */
  const withTex = useCallback(
    async <T,>(p: ImageItem, f: (q: ImageItem & { tex: WebGLTexture }) => Promise<T>): Promise<T> => {
      const live = imagesRef.current.find((q) => q.id === p.id) ?? p;
      if (live.tex) return f(live as ImageItem & { tex: WebGLTexture });
      const tex = await itemTexture(engine!.renderer, live);
      try {
        return await f({ ...live, tex });
      } finally {
        engine!.renderer.deleteTexture(tex);
      }
    },
    [engine],
  );
  useLayoutEffect(() => {
    if (recognizing.current) cancelBusy.current = true;
    setCropping(null);
    setSuggest(null);
  }, [item?.id]);

  // ---- editing (MosaicDocumentState: commitStroke / undo / redo / clearAll) ----
  const compositor = useRef<MaskCompositor | null>(null);
  const editCurrent = useCallback(
    (f: (p: ImageItem) => Partial<ImageItem> | null) =>
      setImages((prev) =>
        prev.map((p) => {
          if (p.id !== item?.id) return p;
          const patch = f(p);
          return patch ? { ...p, ...patch } : p;
        }),
      ),
    [item?.id],
  );
  const commitStrokes = useCallback((strokes: Stroke[]) => editCurrent(() => commitMarks(strokes)), [editCurrent]);
  const undo = useCallback(() => editCurrent((p) => step(p, false)), [editCurrent]);
  const redo = useCallback(() => editCurrent((p) => step(p, true)), [editCurrent]);
  const clearAll = useCallback(() => {
    if (!item?.strokes.length) return;
    editCurrent(clearMarks);
    say("已清空打码和标注，可撤销");
  }, [item, editCurrent, say]);

  // ---- 自动识别: find sensitive text and codes, let the user pick, then mask them in one step ----
  const autoDetect = useCallback(async () => {
    const c = compositor.current;
    if (!item?.tex || !c || busy) return;
    setComparing(false);
    setCropping(null);
    cancelBusy.current = false;
    recognizing.current = true;
    setBusy("正在本机识别敏感信息…");
    try {
      const { list, warning } = await findSensitive(c, item as ImageItem & { tex: WebGLTexture });
      if (cancelBusy.current) return;
      if (list.length) setSuggest({ itemId: item.id, list, off: new Set() });
      if (warning) say(warning);
      else if (!list.length) say("没有找到手机号、地址、证件号等敏感信息");
    } catch (err) {
      if (!cancelBusy.current) say(`识别失败：${err instanceof Error ? err.message : String(err)}`, 5000);
    } finally {
      if (cancelBusy.current) say("已停止识别");
      recognizing.current = false;
      setBusy(null);
    }
  }, [item, busy, say]);
  const cancelSuggest = useCallback(() => setSuggest(null), []);

  // 翻译: the current image / PDF page as it will be exported (masked, rotated, cropped — text
  // under a mask is neither read nor sent), read by Windows OCR, then translated.
  const [translateView, setTranslateView] = useState<TranslateView | null>(null);
  const translateJob = useRef(0);
  const closeTranslate = useCallback(() => {
    translateJob.current++;
    setTranslateView(null);
  }, []);
  // Only OCR uses the text panel. Translation streams to the image itself.
  const toggleOCR = useCallback(async () => {
    if (translateView?.ocr) return closeTranslate();
    const c = compositor.current;
    if (!item?.tex || !c) return;
    const job = ++translateJob.current;
    setTranslateView({ kind: "busy", title: "正在识别文字…", ocr: true });
    try {
      const { pixels, width, height } = readOutput(c, item as ImageItem & { tex: WebGLTexture });
      const result = await translatePixels(pixels, width, height, true);
      if (job === translateJob.current) setTranslateView({ kind: "done", result, ocr: true });
    } catch (err) {
      if (job === translateJob.current) setTranslateView({ kind: "error", message: err instanceof Error ? err.message : String(err), ocr: true });
    }
  }, [item, translateView, closeTranslate]);

  // 原位翻译 (翻译 in the main window): each paragraph's translation painted over it, per image,
  // kept until closed and included in what is exported or copied.
  const [inPlace, setInPlace] = useState<Record<string, InPlace>>({});
  useLayoutEffect(() => setLive(inPlace), [inPlace]);
  const [jobs] = useState(() => new TranslationJobs());
  const closeInPlace = useCallback((id: string) => {
    jobs.close(id);
    setInPlace((all) => {
      const { [id]: _gone, ...rest } = all;
      return rest;
    });
  }, [jobs]);
  useLayoutEffect(() => {
    const expired = jobs.prune(images);
    if (expired.length) setInPlace((all) => {
      const next = { ...all };
      for (const id of expired) delete next[id];
      return next;
    });
  }, [images, jobs]);
  const translateInPlace = useCallback(async (target?: TargetLang) => {
    const c = compositor.current;
    if (!item?.tex || !c) return;
    const id = item.id;
    const job = jobs.start(item);
    const active = () => jobs.current(id, job);
    closeTranslate();
    const original = engine && canUseSourcePixels(item, engine.renderer.maxTextureSize);
    const size = pixelCrop(original ? item.width : item.texWidth, original ? item.height : item.texHeight, item.rotation, item.crop);
    const outW = size.width;
    const put = (f: (v: InPlace) => InPlace) => setInPlace((all) => (active() && all[id] ? { ...all, [id]: f(all[id]) } : all));
    setInPlace((all) => ({ ...all, [id]: { status: "reading", width: outW, height: size.height, blocks: [], translated: [], fits: [], lang: target } }));
    let off: (() => void) | undefined;
    try {
      const update = (next: Block[] | undefined, translated: (string | null)[]) => {
        if (!active()) return;
        put((v) => {
          if (v.status === "done" || v.status === "error") return v;
          const blocks = next ?? v.blocks;
          const font = fontFor(target);
          return { ...v, status: "translating", blocks, translated, font, fits: fitAll(blocks, translated, v, outW, font, true) };
        });
      };
      const readPreview = async () => {
        const { listen } = await import("@tauri-apps/api/event");
        off = await listen<{ job: number; blocks?: Block[]; translated: (string | null)[] }>("translate-overlay-partial", ({ payload }) => {
          if (payload.job === job) update(payload.blocks, payload.translated);
        });
        if (!active()) throw new Error("翻译已取消");
        const { pixels, width, height } = readOutput(c, item as ImageItem & { tex: WebGLTexture });
        return translateOverlay(pixels, width, height, job, target);
      };
      const r = original || (engine && item.source && !item.doc && size.height > 4096 &&
          size.height >= size.width * 2 && item.width === item.texWidth && item.height === item.texHeight)
        ? await translatePage(engine!.renderer, c, item, outW, size.height, job, target, active, update)
        : await readPreview();
      if (!active()) return;
      await decodePatches(r.blocks, active, r.translated);
      if (!active()) return releasePatches(r.blocks);
      const font = fontFor(r.target);
      put((v) => ({ ...v, ...r, status: "done", font, fits: fitAll(r.blocks, r.translated, v, outW, font), lang: codeOfTarget(r.target) }));
    } catch (err) {
      put((v) => ({ ...v, blocks: [], translated: [], fits: [], status: "error", message: err instanceof Error ? err.message : String(err) }));
    } finally {
      off?.();
    }
  }, [item, closeTranslate, jobs, engine]);
  const itemInPlace = item ? inPlace[item.id] : undefined;
  const canShare = !!item && !busy && !suggest && !cropping && (!itemInPlace || itemInPlace.status === "done");
  const batch = useMemo(() => entries.map((e) => images.slice(e.start, e.end))
    .filter((ps) => ps.some((p) => hasEdits(p) || inPlace[p.id]?.status === "done")), [entries, images, inPlace]);
  const toggleInPlace = useCallback(() => {
    if (!item) return;
    if (inPlace[item.id]) closeInPlace(item.id);
    else void translateInPlace(undefined);
  }, [item, inPlace, closeInPlace, translateInPlace]);
  // Never show a pending or completed OCR result for pixels hidden by a later edit.
  useLayoutEffect(closeTranslate, [item?.id, item?.rotation, item?.crop, item?.strokes, closeTranslate]);
  const togglePalette = useCallback(() => {
    if (!item?.tex || cropping || suggest || busy) return;
    closeTranslate();
    if (itemInPlace) closeInPlace(item.id);
    setPaletteOpen(open => !open);
  }, [item, cropping, suggest, busy, closeTranslate, itemInPlace, closeInPlace]);
  useEffect(closePalette, [item?.id, closePalette]);
  useEffect(() => {
    if (cropping || translateView || itemInPlace || suggest || busy || settingsOpen || compressOpen || locked) closePalette();
  }, [cropping, translateView, itemInPlace, suggest, busy, settingsOpen, compressOpen, locked, closePalette]);
  const copyTranslation = useCallback(
    (text: string) =>
      void navigator.clipboard.writeText(text).then(
        () => say("已复制"),
        () => say("复制失败，请重试"),
      ),
    [say],
  );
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
  /** For a PDF: also find and mask the other pages (kinds switched off here are skipped there). */
  const [wholeDoc, setWholeDoc] = useState(true);
  const applySuggest = useCallback(async () => {
    const c = compositor.current;
    if (!suggest || !item || !c || busy || suggest.itemId !== item.id) return;
    const group = Date.now();
    const add = suggest.list.filter((s) => !suggest.off.has(s.id)).map((s) => suggestionStroke(s, item, effect, granularity, group));
    setSuggest(null);
    const pages = item.doc && wholeDoc && entry ? images.slice(entry.start, entry.end) : [];
    if (pages.length < 2) {
      if (!add.length) return;
      commitStrokes([...item.strokes, ...add]);
      say(`已打码 ${add.length} 处，撤销一次即可全部还原`);
      return;
    }
    const skipped = new Set(suggest.list.map((s) => s.kind).filter((k) => suggest.list.every((s) => s.kind !== k || suggest.off.has(s.id))));
    const added = new Map<string, ReturnType<typeof suggestionStroke>[]>();
    if (add.length) added.set(item.id, add);
    cancelBusy.current = false;
    recognizing.current = true;
    const message = await scanRemaining(pages, item.id, () => cancelBusy.current,
      (p, number) => {
        setBusy(`正在识别第 ${number}/${pages.length} 页（Esc 停止）`);
        return withTex(p, (q) => findSensitive(c, q));
      },
      (p, list) => {
        const strokes = list.filter((s) => !skipped.has(s.kind)).map((s) => suggestionStroke(s, p, effect, granularity, group));
        if (strokes.length) added.set(p.id, strokes);
      });
    recognizing.current = false;
    setBusy(null);
    setImages((prev) => prev.map((p) => (added.has(p.id) ? { ...p, ...commitMarks([...p.strokes, ...added.get(p.id)!]) } : p)));
    if (message) return say(message, 5000);
    const total = [...added.values()].reduce((n, l) => n + l.length, 0);
    say(total ? `已在 ${added.size} 页打码 ${total} 处，请核对` : "其余页面未发现敏感信息");
  }, [suggest, item, effect, granularity, commitStrokes, say, wholeDoc, entry, images, withTex, busy]);

  // ---- crop & rotate (beginCrop / applyCrop / cancelCrop / rotateClockwiseInCrop) ----
  const beginCrop = useCallback(() => {
    if (!item?.tex || busy || suggest) return;
    setComparing(false);
    setSuggest(null);
    beforeCrop.current = engine ? { ...engine.view } : null;
    restoreCropView.current = false;
    setCropping({ rot: item.rotation, draft: item.crop, preset: "free" });
  }, [item, engine, busy, suggest]);
  const cancelCrop = useCallback(() => {
    restoreCropView.current = true;
    setCropping(null);
  }, []);
  const applyCrop = useCallback(() => {
    if (!cropping || !item) return;
    const changed = cropping.rot !== item.rotation || !sameCrop(cropping.draft, item.crop);
    if (changed) editCurrent((p) => commitCrop(p, cropping.draft, cropping.rot));
    setCropping(null);
    say("已应用裁剪");
  }, [cropping, item, editCurrent, say]);
  const cropSize = item && cropping ? rotatedSize(item.texWidth, item.texHeight, cropping.rot) : ([1, 1] as const);
  const setCropPreset = useCallback(
    (preset: AspectPreset) =>
      setCropping((c) => {
        if (!c || !item) return c;
        const [rw, rh] = rotatedSize(item.width, item.height, c.rot);
        const r = aspectRatio(preset, rw, rh);
        const area = preset === "original" ? FULL_CROP : engine?.cropViewport() ?? FULL_CROP;
        return { ...c, preset, draft: r ? fittedCrop(area, r, rw, rh) : c.draft };
      }),
    [engine, item],
  );
  const rotateInCrop = useCallback(() => setCropping((c) => c && { ...c, rot: ((c.rot + 1) % 4) as CropDraft["rot"], draft: rotateCropCW(c.draft), preset: "free" }), []);

  /** EXIF of the source file, when the user keeps metadata and the image came from disk. */
  const sourceExif = useCallback(
    async (p: ImageItem) => {
      if (stripExif || !p.path || p.doc || !inTauri) return null;
      try {
        const { invoke } = await import("@tauri-apps/api/core");
        return extractExif(new Uint8Array(await invoke<ArrayBuffer>("read_image", { path: p.path })));
      } catch {
        return null;
      }
    },
    [stripExif],
  );

  /** 贴到屏幕: the picture as it will be exported, pinned on top of everything. */
  const pinCurrent = useCallback(async () => {
    const c = compositor.current;
    if (!item || !c || !canShare) return;
    try {
      await withTex(item, async (q) => {
        const { pixels, width, height } = readOutput(c, q, true);
        const { invoke } = await import("@tauri-apps/api/core");
        await invoke("pin_image", pixels, { headers: { "x-width": String(width), "x-height": String(height) } });
      });
    } catch (err) {
      say(`贴图失败：${String(err)}`);
    }
  }, [item, canShare, say, withTex]);

  const encodeImage = useCallback(async (c: MaskCompositor, p: ImageItem, format: "png" | "jpeg", keepExif = false) => {
    const expected = inPlace[p.id];
    requireTranslation(p.id, expected);
    const original = originalCapture(p, format, !!expected);
    if (original) return new Uint8Array(await original.arrayBuffer());
    const exif = keepExif ? await sourceExif(p) : null;
    if (engine && p.source && canUseSourcePixels(p, engine.renderer.maxTextureSize)) {
      return encodeSourceCrop(engine.renderer, c, p, p.source, format, exif, inPlace[p.id]);
    }
    return withTex(p, (q) => {
      requireTranslation(p.id, expected);
      return renderAndEncode(c, q, format, exif);
    });
  }, [engine, inPlace, sourceExif, withTex]);

  const copyResult = useCallback(async () => {
    const c = compositor.current;
    if (!item || !c) return;
    try {
      const bytes = await encodeImage(c, item, "png");
      await navigator.clipboard.write([new ClipboardItem({ "image/png": new Blob([bytes as BlobPart], { type: "image/png" }) })]);
      say("已复制打码结果");
    } catch (err) {
      say(`复制失败：${String(err)}`);
    }
  }, [item, say, encodeImage]);

  // ---- export (exportImage / batchExportModified) ----
  /** Encode a PDF's pages (in list order) into one image-only PDF at `path`. */
  const exportDoc = useCallback(
    async (c: MaskCompositor, pages: ImageItem[], path: string, label: string) => {
      const out = [];
      const encode = async (p: ImageItem) => {
        requireTranslation(p.id, inPlace[p.id]);
        const jpeg = !hasEdits(p) && !inPlace[p.id] && !p.tex
          ? await encodePlainPage(p)
          : await encodeImage(c, p, "jpeg");
        const [w, h] = outputSize(p);
        const [xScale, yScale] = rotatedSize(...p.doc!.ptPerPx, p.rotation);
        return { jpeg, w, h, pt_w: w * xScale, pt_h: h * yScale };
      };
      // Overlap decoding and encoding while bounding the live set of full-size pages.
      for (let i = 0; i < pages.length;) {
        const pair = pages[i + 1] && pages[i].width * pages[i].height + pages[i + 1].width * pages[i + 1].height <= 10_000_000;
        const group = pages.slice(i, i + (pair ? 2 : 1));
        setBusy(`${label} ${i + 1}/${pages.length} 页…（Esc 取消）`);
        const results = await Promise.allSettled(group.map(encode));
        if (cancelBusy.current) throw new DOMException("已取消", "AbortError");
        for (const result of results) {
          if (result.status === "rejected") throw result.reason;
          out.push(result.value);
        }
        i += group.length;
      }
      for (const p of pages) requireTranslation(p.id, inPlace[p.id]);
      setBusy(`${label}写入文件…`);
      await writePdf(path, out);
    },
    [encodeImage, inPlace],
  );

  /** Ctrl+S: an image, or a PDF page — saved as the whole PDF, or just this page as a picture. */
  const exportCurrent = useCallback(async () => {
    const c = compositor.current;
    if (!item || !c || !canShare) return;
    const pages = item.doc && entry ? images.slice(entry.start, entry.end) : [item];
    const fmt = lastFormat(item);
    let format = fmt;
    let path: string | null = null;
    let asPdf = !!item.doc;
    if (inTauri) {
      const { save } = await import("@tauri-apps/plugin-dialog");
      const dir = lastDir(item);
      const name = `${exportBaseName(item)}.${item.doc ? "pdf" : extOf(fmt)}`;
      const png = { name: item.doc ? "PNG 图片（仅当前页）" : "PNG 图片（无损）", extensions: ["png"] };
      const jpg = { name: item.doc ? "JPEG 图片（仅当前页）" : "JPEG 图片（较小体积）", extensions: ["jpg", "jpeg"] };
      const pdf = { name: `PDF 文档（全部 ${pages.length} 页，打码内容无法还原）`, extensions: ["pdf"] };
      const filters = item.doc ? [pdf, png, jpg] : fmt === "jpeg" ? [jpg, png] : [png, jpg];
      path = await save({ title: item.doc ? "导出 PDF" : "导出图片", defaultPath: dir ? `${dir}\\${name}` : name, filters });
      if (!path) return;
      asPdf = /\.pdf$/i.test(path);
      rememberDir(dirOf(path));
      if (!asPdf) {
        format = formatOfPath(path);
        rememberFormat(format);
      }
    } else if (item.doc) return say("PDF 需要在 Windows 版中导出");
    cancelBusy.current = false;
    setBusy("正在导出…");
    try {
      if (asPdf) await exportDoc(c, pages, path!, "正在导出");
      else {
        const bytes = await encodeImage(c, item, format, true);
        if (path) await writeFile(path, bytes);
        else download(bytes, `${exportBaseName(item)}.${extOf(format)}`, format);
      }
    } catch (err) {
      say(cancelBusy.current ? "已取消导出" : `导出失败：${String(err)}`);
      return;
    } finally {
      setBusy(null);
    }
    const ids = new Set((asPdf ? pages : [item]).map((p) => p.id));
    // Preserve newly arrived screenshots and texture changes during asynchronous export.
    setImages((prev) => prev.map((p) => (ids.has(p.id) ? { ...p, exported: true } : p)));
    if (!asPdf && item.doc) return say(`已导出第 ${curIndex - entry!.start + 1} 页`);
    // Then on to the next entry with something not exported yet.
    const n = entries.length;
    if (n > 1) {
      const next = [...Array(n - 1)].map((_, k) => entries[(entryIndex + 1 + k) % n]).find((e) => images.slice(e.start, e.end).some((p) => !ids.has(p.id) && !p.exported));
      if (next) {
        setCurrent(next.start);
        say(`已导出，已切换至下一个 (${entries.indexOf(next) + 1}/${n})`);
      } else say("已导出（本批已全部完成）");
    } else say(asPdf ? `已导出 PDF（${pages.length} 页）` : "已导出图片");
  }, [item, canShare, images, entries, entry, entryIndex, curIndex, say, encodeImage, exportDoc]);

  /** Everything edited: images as image files, each edited PDF as one PDF (all its pages). */
  // ---- 智能压缩 ----
  const compressedName = (r: CompressResult) => `${(item?.name ?? "").trim() || "图片"}（压缩）.${formatExt(r.format)}`;
  const copyCompressed = async (r: CompressResult) => {
    try {
      if (inTauri) {
        const { invoke } = await import("@tauri-apps/api/core");
        await invoke("copy_compressed", r.bytes, { headers: { "x-name": encodeURIComponent(compressedName(r)) } });
      } else {
        await navigator.clipboard.write([new ClipboardItem({ "image/png": new Blob([r.bytes as BlobPart], { type: "image/png" }) })]);
      }
      setCompressOpen(false);
      say(`已复制压缩后的图片（${formatBytes(r.bytes.length)}）`);
    } catch (err) {
      say(`复制失败：${String(err)}`);
    }
  };
  const saveCompressed = async (r: CompressResult) => {
    if (!item) return;
    const name = compressedName(r);
    const ext = formatExt(r.format);
    try {
      if (inTauri) {
        const { save } = await import("@tauri-apps/plugin-dialog");
        const dir = lastDir(item);
        const path = await save({
          title: "保存压缩后的图片",
          defaultPath: dir ? `${dir}\\${name}` : name,
          filters: [{ name: ext === "jpg" ? "JPEG 图片" : "PNG 图片", extensions: [ext] }],
        });
        if (!path) return;
        rememberDir(dirOf(path));
        await writeFile(path, r.bytes);
      } else {
        download(r.bytes, name, ext === "jpg" ? "jpeg" : "png");
      }
      setImages((prev) => prev.map((p) => (p.id === item.id ? { ...p, exported: true } : p)));
      setCompressOpen(false);
      say(`已保存（${formatBytes(r.bytes.length)}）`);
    } catch (err) {
      say(`保存失败：${String(err)}`);
    }
  };

  const exportBatch = useCallback(async () => {
    const c = compositor.current;
    if (!c || !canShare) return;
    const todo = batch;
    if (!todo.length) {
      say("当前没有已打码或编辑过的图片");
      return;
    }
    const docs = todo.filter((ps) => ps[0].doc).length;
    const pics = todo.length - docs;
    const what = [pics && `${pics} 张图片`, docs && `${docs} 个 PDF`].filter(Boolean).join("、");
    let dir: string | null = null;
    if (inTauri) {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const picked = await open({ directory: true, title: `选择导出文件夹（${what}）`, defaultPath: lastDir(item ?? undefined) ?? undefined });
      if (!picked || Array.isArray(picked)) return;
      dir = picked;
      rememberDir(dir);
    } else if (docs) return say("PDF 需要在 Windows 版中导出");
    const done = new Set<string>();
    cancelBusy.current = false;
    try {
      for (const [k, ps] of todo.entries()) {
        if (cancelBusy.current) break;
        const p = ps[0];
        setBusy(`正在导出 ${k + 1}/${todo.length}…`);
        if (p.doc) await exportDoc(c, ps, await uniquePath(dir!, exportBaseName(p), "pdf"), `正在导出 ${k + 1}/${todo.length}：`);
        else {
          const format = lastFormat(p);
          const bytes = await encodeImage(c, p, format, true);
          if (dir) await writeFile(await uniquePath(dir, exportBaseName(p), extOf(format)), bytes);
          else download(bytes, `${exportBaseName(p)}.${extOf(format)}`, format);
        }
        ps.forEach((q) => done.add(q.id));
      }
    } catch (err) {
      if (!cancelBusy.current) say(`导出中断：${String(err)}`);
    } finally {
      setBusy(null);
      setImages((prev) => prev.map((p) => (done.has(p.id) ? { ...p, exported: true } : p)));
    }
    if (todo.every((ps) => done.has(ps[0].id))) say(`已批量导出 ${what}`);
    else if (cancelBusy.current) say("已停止导出");
  }, [batch, item, canShare, say, encodeImage, exportDoc]);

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
      // Files from a second launch while CatHide sits in the tray.
      let offPaths: (() => void) | undefined;
      void import("@tauri-apps/api/event").then(async ({ listen }) => {
        const off = await listen<string[]>("open-paths", (e) => e.payload.length && incoming({ kind: "paths", paths: e.payload }));
        if (cancelled) off();
        else offPaths = off;
      });
      return () => {
        cancelled = true;
        unlisten?.();
        offPaths?.();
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
  }, [engine, incoming, load]);

  // ---- keyboard: customisable shortcuts (Settings → 快捷键); Ctrl+, opens settings ----
  useEffect(() => {
    if (!engine) return;
    const keydown = (e: KeyboardEvent) => {
      if (busy) {
        if (e.key === "Escape") cancelBusy.current = true;
        return;
      }
      if (settingsOpen || welcomeOpen || compressOpen || locked || e.defaultPrevented || (e.target as HTMLElement)?.closest?.("input, textarea")) return;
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
      if (hasImage && !item?.doc && !e.ctrlKey && !e.metaKey && !e.altKey && engine.navigatePage(e.key)) {
        e.preventDefault();
        return;
      }
      if (cropping) {
        if (e.key === "Enter") applyCrop();
        else if (e.key === "Escape") cancelCrop();
        else return;
        e.preventDefault();
        return;
      }
      if (translateView && e.key === "Escape") {
        e.preventDefault();
        closeTranslate();
        return;
      }
      if (itemInPlace && item && e.key === "Escape") {
        e.preventDefault();
        closeInPlace(item.id);
        return;
      }
      if (item?.doc && (e.key === "PageDown" || e.key === "PageUp") && !e.ctrlKey && !e.altKey) {
        e.preventDefault();
        goToPage(curIndex - entry!.start + (e.key === "PageDown" ? 1 : -1));
        return;
      }
      if (hasImage && e.key === "\\") {
        e.preventDefault();
        setComparing(true);
        return;
      }
      // Arrow keys move a zoomed-in picture or a long screenshot.
      if (hasImage && ARROWS[e.key] && !e.ctrlKey && !e.metaKey && !e.altKey) {
        e.preventDefault();
        held.add(e.key);
        steer(e.shiftKey);
        return;
      }
      if (e.key === "Shift" && held.size) steer(true);
      const handlers: Partial<Record<Action, () => void>> = {
        openImage: openImages,
        pasteImage: () => void pasteClipboard(),
        ...(hasImage && {
          toolMosaic: () => setTool("mosaic"),
          toolRectangle: () => setTool("rectangle"),
          toolEraser: () => setTool("eraser"),
          autoDetect: () => void autoDetect(),
          ...(inTauri && { ocrText: toggleOCR, translate: toggleInPlace, palette: () => { if (!e.repeat) togglePalette(); } }),
          exportCurrent: () => void exportCurrent(),
          undo,
          redo,
          copyResult: () => void copyResult(),
          previousImage: () => select(current - 1),
          nextImage: () => select(current + 1),
          zoomIn: () => engine.zoomIn(),
          zoomOut: () => engine.zoomOut(),
          zoomFit: () => engine.fit(),
        }),
      };
      for (const a of ACTIONS) {
        const run = handlers[a.id];
        if (run && shortcuts.matches(a.id, e)) {
          e.preventDefault();
          run();
          return;
        }
      }
      // Keep custom bindings ahead of the built-in annotation shortcuts.
      if (!hasImage || e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
      const pen = matches(e, { key: "p" });
      if (pen || matches(e, { key: "l" })) {
        e.preventDefault();
        setTool(pen ? "pen" : "arrow");
      } else if (tool !== "rectangle" && (e.code === "BracketLeft" || e.code === "BracketRight")) {
        e.preventDefault();
        const step = e.code === "BracketLeft" ? -1 : 1;
        setInkWidth(inkWidth + step);
      }
    };
    // Arrow keys held for panning, and the direction they add up to.
    const held = new Set<string>();
    const steer = (fast: boolean) => {
      let dx = 0, dy = 0;
      for (const k of held) (dx += ARROWS[k][0]), (dy += ARROWS[k][1]);
      engine.setKeyPan(Math.sign(dx), Math.sign(dy), fast);
    };
    const keyup = (e: KeyboardEvent) => {
      if (e.key === "\\" || e.code === "Backslash") setComparing(false);
      if (held.delete(e.key) || e.key === "Shift") steer(e.shiftKey);
    };
    const letGo = () => (held.clear(), engine.setKeyPan(0, 0, false), setComparing(false));
    window.addEventListener("keydown", keydown);
    window.addEventListener("keyup", keyup);
    window.addEventListener("blur", letGo);
    return () => {
      window.removeEventListener("keydown", keydown);
      window.removeEventListener("keyup", keyup);
      window.removeEventListener("blur", letGo);
      letGo();
    };
  }, [engine, tool, inkWidth, setInkWidth, hasImage, images.length, curIndex, item, entry, goToPage, busy, locked, compressOpen, current, cropping, suggest, applySuggest, cancelSuggest, autoDetect, translateView, toggleOCR, closeTranslate, itemInPlace, closeInPlace, toggleInPlace, settingsOpen, welcomeOpen, shortcuts, togglePalette, openImages, pasteClipboard, closeToHome, select, removeRange, exportCurrent, exportBatch, undo, redo, clearAll, copyResult, beginCrop, applyCrop, cancelCrop]);

  const sourcePixels = engine && item && canUseSourcePixels(item, engine.renderer.maxTextureSize);
  const dimensions = item && !item.doc
    ? pixelCrop(sourcePixels ? item.width : item.texWidth, sourcePixels ? item.height : item.texHeight,
        cropping?.rot ?? item.rotation, cropping?.draft ?? item.crop)
    : null;
  const title: TitleInfo | null = item
    ? {
        name: item.name,
        ext: item.ext,
        dims: dimensions ? `${dimensions.width} × ${dimensions.height}` : null,
        position: multi ? `${entryIndex + 1}/${entries.length}` : null,
      }
    : null;

  return (
    <>
      <canvas ref={canvas} className="stage" aria-hidden="true" />
      <div className={settingsOpen || welcomeOpen || compressOpen || confirmHome || confirmQuit || pending || locked ? "ui modal" : "ui"}>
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
              canShare={canShare}
              canUndo={!busy && !cropping && !suggest && !!item && hasStep(item, false)}
              canClear={!busy && !cropping && !suggest && !!item?.strokes.length}
              canRedo={!busy && !cropping && !suggest && !!item && hasStep(item, true)}
              cropActive={!!cropping || (!!item && (item.rotation !== 0 || !sameCrop(item.crop, FULL_CROP)))}
              shortcuts={shortcuts}
              onSettings={() => setSettingsOpen(true)}
              comparing={comparing}
              onBack={closeToHome}
              onOpen={openImages}
              onExport={(batch) => void (batch ? exportBatch() : exportCurrent())}
              onCompress={() => canShare && setCompressOpen(true)}
              onPin={inTauri ? () => void pinCurrent() : undefined}
              isPdf={!!item?.doc}
              batchCount={batch.length}
              onUndo={undo}
              onRedo={redo}
              onClear={clearAll}
              onCrop={cropping ? cancelCrop : beginCrop}
              canDetect={canDetect && !busy && !cropping && !suggest && !!item?.tex}
              detectActive={!!suggest}
              onDetect={suggest ? cancelSuggest : () => void autoDetect()}
              onPalette={inTauri ? togglePalette : undefined}
              paletteActive={paletteOpen}
              onOcr={inTauri ? toggleOCR : undefined}
              ocrActive={!!translateView?.ocr}
              onTranslate={inTauri ? toggleInPlace : undefined}
              translateActive={!!itemInPlace || (!!translateView && !translateView.ocr)}
              onCompare={setComparing}
              onTheme={(t) => {
                setTheme(t);
                say(`外观：${THEME_TITLE[t]}`);
              }}
              onRename={(stem) => {
                // A PDF's pages share one name.
                const doc = item?.doc?.id;
                setImages((prev) => prev.map((p, i) => (i === curIndex || (doc && p.doc?.id === doc) ? { ...p, name: stem, customName: true } : p)));
              }}
            />

            <MaskTools
              item={item}
              tool={tool}
              effect={effect}
              granularity={granularity}
              inkColor={inkColor}
              inkWidth={inkWidth}
              curved={curved}
              comparing={comparing}
              rot={cropping ? cropping.rot : (item?.rotation ?? 0)}
              crop={cropping ? FULL_CROP : (item?.crop ?? FULL_CROP)}
              disabled={!item?.tex || paletteOpen || !!cropping || !!suggest || !!busy || settingsOpen || welcomeOpen || compressOpen || !!locked || confirmHome || confirmQuit}
              onCommit={commitStrokes}
              compositorRef={compositor}
            />

            {itemInPlace && item && !comparing && !cropping && <TranslationLayer state={itemInPlace} item={item} />}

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
                original={rotatedSize(item.width, item.height, cropping.rot)}
                rw={cropSize[0]}
                rh={cropSize[1]}
                ratio={aspectRatio(cropping.preset, ...rotatedSize(item.width, item.height, cropping.rot))}
                onChange={(draft) => setCropping((c) => c && { ...c, draft })}
              />
            )}

            {!hasImage && !settingsOpen && !welcomeOpen && (
              <EmptyState dropping={dropping} onOpen={openImages} onPaste={pasteClipboard}
                onCapture={inTauri && !isMac ? async () => {
                  try {
                    const { invoke } = await import("@tauri-apps/api/core");
                    await invoke("start_capture");
                  } catch { say("无法启动截图，请重试"); }
                } : undefined}
              />
            )}

            <div className={showDock ? "bottom with-strip" : hasImage ? "bottom" : "bottom empty"}>
              {toast && (
                <div className="toast acrylic" role="status">
                  {toast}
                </div>
              )}
              {newVersion && !settingsOpen && (
                <div className="update-banner acrylic" role="status">
                  <i className="update-icon" aria-hidden>
                    <ArrowDownToLine size={14} strokeWidth={2.2} />
                  </i>
                  <span>发现新版本 {newVersion}</span>
                  <button className="btn small primary" onClick={() => openSettings("update")}>
                    立即更新
                  </button>
                  <button className="icon-btn" aria-label="稍后再说" data-tip="稍后再说" onClick={() => setNewVersion(null)}>
                    <X size={13} strokeWidth={2} />
                  </button>
                </div>
              )}
              {hasImage && cropping && (
                <CropPill
                  draft={cropping}
                  onPage={engine && readingPage ? (action) => {
                    const visible = engine.cropViewport();
                    if (visible) setCropping((c) => c && { ...c, draft: cropPage(c.draft, visible, action), preset: "free" });
                  } : undefined}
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
                  onApply={() => void applySuggest()}
                  docPages={item?.doc && entry ? entry.end - entry.start : 0}
                  wholeDoc={wholeDoc}
                  onWholeDoc={setWholeDoc}
                />
              )}
              {hasImage && !cropping && !suggest && (
                <ControlPill
                  tool={tool}
                  effect={effect}
                  granularity={granularity}
                  inkColor={inkColor}
                  widthFor={widthFor}
                  onInkColor={setInkColor}
                  onInkWidth={setInkWidth}
                  curved={curved}
                  onCurved={setCurved}
                  onTool={setTool}
                  onEffect={setEffect}
                  onGranularity={setGranularity}
                />
              )}
              {showDock && !cropping && (
                <Filmstrip
                  tiles={tiles}
                  pageCount={item?.doc && entry ? entry.end - entry.start : 0}
                  onPage={goToPage}
                  current={curIndex}
                  collapsed={zoomedIn && dockCollapsed}
                  collapsible={zoomedIn}
                  onCollapse={setDockCollapsed}
                  onSelect={select}
                  onNeedThumbs={needThumbs}
                  onRemove={(i, whole) => {
                    const e = whole ? entries.find((x) => i >= x.start && i < x.end) : null;
                    if (e) removeRange(e.start, e.end);
                    else removeRange(i);
                  }}
                  onAdd={openImages}
                />
              )}
            </div>

            {confirmHome && (
              <ConfirmDialog
                title={`还有 ${unsaved} 个已编辑的图片或 PDF 未导出`}
                message="返回主界面后，未导出的打码修改将会丢失。"
                confirmLabel="仍然返回"
                danger
                onConfirm={closeAll}
                onCancel={() => setConfirmHome(false)}
              />
            )}
            {confirmQuit && (
              <ConfirmDialog
                title={`还有 ${unsaved} 个已编辑的图片或 PDF 未导出`}
                message="退出猫猫藏藏后，未导出的打码修改将会丢失。关掉窗口则会保留它们。"
                confirmLabel="仍然退出"
                danger
                onConfirm={quitNow}
                onCancel={() => setConfirmQuit(false)}
              />
            )}
            {busy && (
              <div className="busy" aria-live="polite">
                {busy}
              </div>
            )}
            {item && !item.tex && !busy && (
              <div className="busy loading" aria-live="polite">
                {item.doc ? `正在加载第 ${curIndex - (entry?.start ?? 0) + 1} 页…` : "正在加载图片…"}
              </div>
            )}
            {locked && (
              <PasswordDialog
                name={locked.paths[0].split(/[\\/]/).pop()!}
                error={locked.error}
                onSubmit={(pw) => void unlock(pw)}
                onCancel={() => setLocked(locked.paths.length > 1 ? { ...locked, paths: locked.paths.slice(1), error: undefined } : null)}
              />
            )}
            {compressOpen && item && (
              <SmartCompressDialog
                render={() => withTex(item, async (q) => renderOutput(compositor.current!, q))}
                onClose={() => setCompressOpen(false)}
                onCopy={(r) => void copyCompressed(r)}
                onSave={(r) => void saveCompressed(r)}
              />
            )}
            {paletteOpen && engine && item?.tex && !cropping && (
              <Palette engine={engine} item={item} compositor={compositor} onClose={closePalette}
                onApply={color => {
                  setInkColor(color);
                  if (tool !== "arrow") setTool("pen");
                  closePalette();
                  say(tool === "arrow" ? "已用于箭头" : "已用于画笔");
                }} />
            )}
            {hasImage && translateView && !cropping && <TranslatePanel view={translateView} onCopy={copyTranslation} onClose={closeTranslate} />}
            {hasImage && item && itemInPlace && !translateView && !cropping && (
              <InPlaceBar
                key={item.id}
                state={itemInPlace}
                onCopy={() => copyTranslation(translatedText(itemInPlace))}
                onList={() =>
                  setTranslateView({
                    kind: "done",
                    result: {
                      original: itemInPlace.blocks.map((b) => b.text).join("\n"),
                      text: translatedText(itemInPlace),
                      target: itemInPlace.target ?? "",
                      provider: itemInPlace.provider ?? "",
                    },
                  })
                }
                onCompare={setComparing}
                onRetry={() => void translateInPlace(itemInPlace.lang ? codeOfTarget(itemInPlace.lang) : undefined)}
                onTarget={(t) => void translateInPlace(t)}
                onClose={() => closeInPlace(item.id)}
              />
            )}
            {welcomeOpen && !settingsOpen && <WelcomeDialog prefs={prefs} onClose={() => setWelcomeOpen(false)} />}
            {settingsOpen && <SettingsDialog
                prefs={prefs}
                stripExif={stripExif}
                onStripExif={setStripExif}
                onQuit={() => (unsaved > 0 ? (setSettingsOpen(false), setConfirmQuit(true)) : quitNow())}
                unsaved={unsaved}
                newVersion={newVersion}
                focusUpdate={settingsFocus === "update"}
                onUpdateStarted={() => setSettingsFocus(null)}
                onWelcome={() => (setSettingsOpen(false), setWelcomeOpen(true))}
                onClose={() => (setSettingsOpen(false), setSettingsFocus(null))}
              />}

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

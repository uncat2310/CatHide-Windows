import { GlassRenderer } from "./renderer";
import { clamp, stepSprings } from "./spring";
import { rotatedSize, rotatedToSource, sourceToRotated, type CropRect, type Rotation } from "../lib/crop";
import { DEFAULT_GLASS, visibleSize, type GlassParams, type GlassShape, type Lens, type SceneImage, type Theme, type View } from "./types";

export interface SurfaceOptions {
  /** Corner radius in CSS px, or "capsule" for fully rounded ends. */
  radius: number | "capsule";
  /** How much the glass veils a backdrop too dark or bright for the content on top (0–0.5). */
  frost?: number;
  /** Extra width (CSS px) added symmetrically, e.g. while the Dock magnifies. */
  extraWidth?: () => number;
  /** Drop shadow strength, 0–1 (default 1). */
  shadow?: number;
}

export interface LensProvider {
  /** Called once per frame; returns the lens to draw or null. */
  update(): Lens | null;
}

type Ticker = (dt: number) => void;

/** Drawing tools get the left button; panning is right/middle drag or Space + drag. */
export interface CanvasTool {
  /** Return true to take the gesture (the pointer is then captured until up). */
  down(e: PointerEvent): boolean;
  move(e: PointerEvent): void;
  up(e: PointerEvent): void;
  /** Pointer position for the brush cursor, or null when it leaves the canvas. */
  hover(e: PointerEvent | null): void;
}
type ViewListener = (v: View) => void;

// Same limits as MosaicDocumentState / MosaicCanvasView on the Mac.
const MIN_ZOOM = 0.1;
/** Duration of fitSmoothly. */
const GLIDE_S = 0.34;
const MAX_ZOOM = 8;
const MAX_FIT = 2;
const ZOOM_STEP = 1.25;
const TOP_INSET = 54;

/**
 * Drives the frame loop: steps springs, lets controls update, gathers glass shapes from
 * registered DOM elements, and re-renders only when something visible changed.
 */
export class GlassEngine {
  readonly renderer: GlassRenderer;
  params: GlassParams = { ...DEFAULT_GLASS };
  view: View = { x: 0, y: 0, zoom: 1, fit: 1, mode: "fit" };
  image: SceneImage | null = null;
  /** Opacity of the app background around the image (< 1 lets the Acrylic window backdrop show through). */
  backdropAlpha = 1;

  private surfaces = new Map<HTMLElement, SurfaceOptions>();
  private lenses = new Set<LensProvider>();
  private tickers = new Set<Ticker>();
  private viewListeners = new Set<ViewListener>();
  private theme: Theme;
  private lastKey = "";
  private _force = true;
  private raf = 0;
  private last = performance.now();
  /** Frames in a row in which nothing moved: after a second of that the loop stops asking for
   * frames and only looks a few times a second (an idle window costs next to no CPU or GPU)
   * until something happens. */
  private quiet = 0;
  private sleeping = 0;
  private bottomInset = 74;
  private glide: { from: View; p: number } | null = null;
  private cleanup: (() => void)[] = [];
  private tool: CanvasTool | null = null;
  private spaceDown = false;

  constructor(private canvas: HTMLCanvasElement, readonly overlay: HTMLElement) {
    this.renderer = new GlassRenderer(canvas);
    this.theme = readTheme();
    this.resize();

    const ro = new ResizeObserver(() => this.resize());
    ro.observe(canvas);
    const mo = new MutationObserver(() => this.refreshTheme());
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
    const mq = matchMedia("(prefers-color-scheme: dark)");
    const onScheme = () => this.refreshTheme();
    mq.addEventListener("change", onScheme);
    this.cleanup.push(() => ro.disconnect(), () => mo.disconnect(), () => mq.removeEventListener("change", onScheme));
    this.attachPanZoom();

    const loop = (now: number) => {
      this.frame(now);
      if (this.quiet > QUIET && !this._force) this.sleeping = window.setTimeout(() => ((this.sleeping = 0), (this.raf = requestAnimationFrame(loop))), IDLE_POLL);
      else this.raf = requestAnimationFrame(loop);
    };
    // Anything the user does, any animation or change to the page: back to every frame at once.
    const wake = () => {
      this.quiet = 0;
      if (!this.sleeping) return;
      clearTimeout(this.sleeping);
      this.sleeping = 0;
      this.last = performance.now();
      this.raf = requestAnimationFrame(loop);
    };
    const events = ["pointerdown", "pointermove", "pointerup", "wheel", "keydown", "keyup", "transitionrun", "animationstart", "focusin", "dragover", "drop"];
    for (const t of events) window.addEventListener(t, wake, { capture: true, passive: true });
    const changes = new MutationObserver(wake);
    changes.observe(document.body, { subtree: true, childList: true, attributes: true, characterData: true });
    this.cleanup.push(() => events.forEach((t) => window.removeEventListener(t, wake, { capture: true })), () => changes.disconnect());
    this.wake = wake;
    this.raf = requestAnimationFrame(loop);
  }

  /** Back to drawing every frame (something is about to change). */
  wake: () => void = () => {};

  /** Draw on the next frame. */
  private get force() {
    return this._force;
  }
  private set force(v: boolean) {
    this._force = v;
    if (v) this.wake();
  }

  destroy() {
    cancelAnimationFrame(this.raf);
    clearTimeout(this.sleeping);
    this.cleanup.forEach((f) => f());
  }

  // ---- registration ----
  addSurface(el: HTMLElement, opts: SurfaceOptions) {
    this.surfaces.set(el, opts);
    return () => void this.surfaces.delete(el);
  }
  addLens(p: LensProvider) {
    this.lenses.add(p);
    return () => void this.lenses.delete(p);
  }
  addTicker(fn: Ticker) {
    this.tickers.add(fn);
    return () => void this.tickers.delete(fn);
  }
  onView(fn: ViewListener) {
    this.viewListeners.add(fn);
    fn(this.view);
    return () => void this.viewListeners.delete(fn);
  }

  setTool(tool: CanvasTool | null) {
    this.tool = tool;
  }

  get canvasEl() {
    return this.canvas;
  }

  /** Screen point → unrotated texture pixels (undoing the crop and rotation shown). */
  viewToImage(clientX: number, clientY: number) {
    const r = this.canvas.getBoundingClientRect();
    const qx = (clientX - r.left - this.view.x) / this.view.zoom;
    const qy = (clientY - r.top - this.view.y) / this.view.zoom;
    const img = this.image;
    if (!img) return { x: qx, y: qy };
    const [rw, rh] = rotatedSize(img.width, img.height, img.rot);
    const [x, y] = rotatedToSource(qx + img.crop.x * rw, qy + img.crop.y * rh, img.rot, img.width, img.height);
    return { x, y };
  }

  /** Unrotated texture pixels → position in the canvas (the inverse of viewToImage, without the canvas offset). */
  imageToView(x: number, y: number) {
    const img = this.image;
    if (!img) return { x: this.view.x + x * this.view.zoom, y: this.view.y + y * this.view.zoom };
    const [rw, rh] = rotatedSize(img.width, img.height, img.rot);
    const [qx, qy] = sourceToRotated(x, y, img.rot, img.width, img.height);
    return { x: this.view.x + (qx - img.crop.x * rw) * this.view.zoom, y: this.view.y + (qy - img.crop.y * rh) * this.view.zoom };
  }

  /** Show a different rotation / crop of the current image and refit. */
  setTransform(rot: Rotation, crop: CropRect) {
    if (!this.image) return;
    const c = this.image.crop;
    if (this.image.rot === rot && c.x === crop.x && c.y === crop.y && c.w === crop.w && c.h === crop.h) return;
    this.image = { ...this.image, rot, crop };
    this.fit();
    this.force = true;
  }

  // ---- image & view ----
  /** Swap the texture shown (composite / original) without refitting the view. */
  setSceneTexture(tex: WebGLTexture) {
    if (!this.image || this.image.tex === tex) {
      this.force = true;
      return;
    }
    this.image = { ...this.image, tex };
    this.force = true;
  }

  setImage(img: SceneImage | null) {
    this.image = img;
    this.fit();
    this.force = true;
  }

  /** Space reserved under the image for the floating controls (162 with the filmstrip, 74 without). */
  setBottomInset(px: number) {
    if (px === this.bottomInset) return;
    this.bottomInset = px;
    if (this.view.mode === "fit") this.fit();
  }

  get isZoomedBeyondFit() {
    return this.view.mode === "custom" && this.view.zoom > this.view.fit * 1.04;
  }

  /** Fit the image in the open area between the title bar and the bottom controls (max 2×). */
  fit() {
    this.glide = null;
    this.view = this.fittedView();
    this.emitView();
  }

  /** Ease from the current (zoomed / panned) view back to the fitted one, e.g. when cropping starts. */
  fitSmoothly() {
    if (!this.image || this.view.mode === "fit") return this.fit();
    this.glide = { from: { ...this.view }, p: 0 };
  }

  private fittedView(): View {
    const fit = this.fitScale();
    if (!this.image) return { x: 0, y: 0, zoom: 1, fit: 1, mode: "fit" };
    const [iw, ih] = visibleSize(this.image);
    const vh = this.viewportHeight();
    // A long screenshot fills the width and starts at its top; the right button moves along it.
    if (this.isLong()) {
      const z = this.longScale();
      return { zoom: z, fit: z, mode: "fit", x: (this.canvas.clientWidth - iw * z) / 2, y: TOP_INSET + 14 };
    }
    return { zoom: fit, fit, mode: "fit", x: (this.canvas.clientWidth - iw * fit) / 2, y: TOP_INSET + (vh - ih * fit) / 2 };
  }

  /** Fitting the width would make it more than about two screens tall. */
  private isLong() {
    if (!this.image) return false;
    const [, ih] = visibleSize(this.image);
    return ih * this.longScale() > this.viewportHeight() * 2;
  }

  private longScale() {
    const [iw] = visibleSize(this.image!);
    const availW = Math.max(80, Math.min(this.canvas.clientWidth - 48, 1100));
    return Math.min(availW / Math.max(1, iw), MAX_FIT);
  }

  /** One frame of fitSmoothly: ease-out cubic over GLIDE_S, toward the fit for the current layout. */
  private stepGlide(dt: number) {
    const g = this.glide!;
    g.p = Math.min(1, g.p + dt / GLIDE_S);
    const to = this.fittedView();
    if (g.p >= 1) return this.fit();
    const e = 1 - (1 - g.p) ** 3;
    const mix = (a: number, b: number) => a + (b - a) * e;
    this.view = { ...to, x: mix(g.from.x, to.x), y: mix(g.from.y, to.y), zoom: mix(g.from.zoom, to.zoom) };
    this.emitView();
  }

  zoomIn() {
    this.zoomAt(this.view.zoom * ZOOM_STEP);
  }
  zoomOut() {
    this.zoomAt(this.view.zoom / ZOOM_STEP);
  }

  /** Zoom to `zoom` (image px → CSS px) keeping the screen point (cx, cy) fixed. */
  zoomAt(zoom: number, cx = this.canvas.clientWidth / 2, cy = TOP_INSET + this.viewportHeight() / 2) {
    if (!this.image) return;
    this.glide = null;
    const v = this.view;
    const z = clamp(zoom, MIN_ZOOM, MAX_ZOOM);
    v.x = cx - ((cx - v.x) * z) / v.zoom;
    v.y = cy - ((cy - v.y) * z) / v.zoom;
    v.zoom = z;
    v.mode = "custom";
    this.emitView();
  }

  panBy(dx: number, dy: number) {
    if (!this.image) return;
    if (this.view.mode === "fit") {
      if (!this.isLong()) return;
      this.view.mode = "custom";
    }
    this.glide = null;
    // Not past the window: a picture larger than the open area keeps covering it (to within a
    // small margin), a smaller one stays inside it. One already further out (zoomed about the
    // pointer) can still be brought back, never pushed further away.
    const [iw, ih] = visibleSize(this.image);
    const v = this.view;
    const pad = 14;
    const along = (pos: number, d: number, size: number, start: number, len: number) => {
      const [lo, hi] = size > len - 2 * pad ? [start + len - pad - size, start + pad] : [start, start + len - size];
      return d > 0 ? Math.min(pos + d, Math.max(pos, hi)) : Math.max(pos + d, Math.min(pos, lo));
    };
    v.x = along(v.x, dx, iw * v.zoom, 0, this.canvas.clientWidth);
    v.y = along(v.y, dy, ih * v.zoom, TOP_INSET, this.viewportHeight());
    this.emitView();
  }

  /** Arrow keys held: the view glides that way (dx, dy each -1, 0 or 1; both 0 stops), faster
   * with Shift. A tap moves a little; a hold speeds up over the first moment and travels. */
  setKeyPan(dx: number, dy: number, fast: boolean) {
    const was = this.keyPan.dx || this.keyPan.dy;
    this.keyPan = { dx, dy, fast, t: was ? this.keyPan.t : 0 };
    if (!dx && !dy) return;
    // A tap moves at once (a short press may end before the next frame).
    if (!was) {
      const step = (fast ? 120 : 40) / (Math.hypot(dx, dy) || 1);
      this.panBy(-dx * step, -dy * step);
    }
    this.wake();
  }
  private keyPan = { dx: 0, dy: 0, fast: false, t: 0 };

  private stepKeyPan(dt: number) {
    const k = this.keyPan;
    k.t += dt;
    const speed = (k.fast ? 2600 : 1100) * Math.min(1, 0.35 + k.t * 2.6);
    const len = Math.hypot(k.dx, k.dy) || 1;
    this.panBy((-k.dx / len) * speed * dt, (-k.dy / len) * speed * dt);
  }

  private viewportHeight() {
    return Math.max(80, this.canvas.clientHeight - TOP_INSET - this.bottomInset);
  }

  private fitScale() {
    if (!this.image) return 1;
    const availW = Math.max(80, this.canvas.clientWidth - 48);
    const availH = Math.max(80, this.viewportHeight() - 28);
    const [iw, ih] = visibleSize(this.image);
    return Math.min(availW / Math.max(1, iw), availH / Math.max(1, ih), MAX_FIT);
  }

  private emitView() {
    for (const fn of this.viewListeners) fn(this.view);
  }

  // ---- internals ----
  private resize() {
    this.renderer.resize(this.canvas.clientWidth, this.canvas.clientHeight, window.devicePixelRatio);
    if (this.view.mode === "fit") this.fit();
    else this.view.fit = this.fitScale();
    this.force = true;
  }

  private refreshTheme() {
    this.theme = readTheme();
    this.force = true;
  }

  private attachPanZoom() {
    const c = this.canvas;
    let pan: { x: number; y: number } | null = null;
    let drawing = false;
    const panCursor = () => c.classList.toggle("pan-ready", this.spaceDown && this.view.mode === "custom");
    const down = (e: PointerEvent) => {
      if (e.button === 0 && !this.spaceDown && this.tool?.down(e)) {
        c.setPointerCapture(e.pointerId);
        drawing = true;
        return;
      }
      // Right / middle drag, or Space + left drag, moves the picture: one zoomed in, or a long
      // screenshot (taller than the window even fitted). A picture that fits stays centred.
      if ((this.view.mode === "fit" && !this.isLong()) || !(e.button === 1 || e.button === 2 || (e.button === 0 && this.spaceDown))) return;
      e.preventDefault();
      c.setPointerCapture(e.pointerId);
      pan = { x: e.clientX, y: e.clientY };
      c.classList.add("panning");
    };
    const move = (e: PointerEvent) => {
      if (drawing) {
        this.tool?.move(e);
      } else if (pan) {
        this.panBy(e.clientX - pan.x, e.clientY - pan.y);
        pan = { x: e.clientX, y: e.clientY };
      }
      this.tool?.hover(this.spaceDown || pan ? null : e);
    };
    const up = (e: PointerEvent) => {
      if (drawing) {
        drawing = false;
        this.tool?.up(e);
      }
      pan = null;
      c.classList.remove("panning");
    };
    const leave = () => this.tool?.hover(null);
    const wheel = (e: WheelEvent) => {
      e.preventDefault();
      if (!this.image) return;
      // The wheel zooms (about the pointer), long screenshots too; moving is the right button's.
      // Pinch on a precision touchpad arrives as ctrl+wheel with small deltas.
      const k = e.ctrlKey ? 0.01 : 0.0015;
      this.zoomAt(this.view.zoom * Math.exp(-e.deltaY * k), e.clientX, e.clientY);
    };
    const menu = (e: MouseEvent) => e.preventDefault();
    const key = (e: KeyboardEvent) => {
      if (e.key !== " " || (e.target as HTMLElement)?.closest?.("input, textarea, button")) return;
      e.preventDefault();
      this.spaceDown = e.type === "keydown";
      panCursor();
    };
    c.addEventListener("pointerdown", down);
    c.addEventListener("pointermove", move);
    c.addEventListener("pointerup", up);
    c.addEventListener("pointercancel", up);
    c.addEventListener("pointerleave", leave);
    c.addEventListener("wheel", wheel, { passive: false });
    c.addEventListener("contextmenu", menu);
    window.addEventListener("keydown", key);
    window.addEventListener("keyup", key);
    this.cleanup.push(() => {
      c.removeEventListener("pointerdown", down);
      c.removeEventListener("pointermove", move);
      c.removeEventListener("pointerup", up);
      c.removeEventListener("pointercancel", up);
      c.removeEventListener("pointerleave", leave);
      c.removeEventListener("wheel", wheel);
      c.removeEventListener("contextmenu", menu);
      window.removeEventListener("keydown", key);
      window.removeEventListener("keyup", key);
    });
  }

  /** Where the glass panels are now (CSS px), for layers that must stay out from under them. */
  glassShapes(): GlassShape[] {
    return this.collectShapes();
  }

  private collectShapes(): GlassShape[] {
    const out: GlassShape[] = [];
    for (const [el, o] of this.surfaces) {
      // Hidden panels (e.g. the bottom bars while a dialog is open) leave no glass behind.
      if (!el.isConnected || !el.checkVisibility({ visibilityProperty: true })) continue;
      const r = el.getBoundingClientRect();
      if (r.width < 1 || r.height < 1) continue;
      const half = Math.min(r.width, r.height) / 2;
      out.push({
        cx: r.left + r.width / 2,
        cy: r.top + r.height / 2,
        hw: r.width / 2 + (o.extraWidth?.() ?? 0) / 2,
        hh: r.height / 2,
        radius: o.radius === "capsule" ? half : Math.min(o.radius, half),
        frost: o.frost ?? 0,
        shadow: o.shadow ?? 1,
      });
    }
    return out;
  }

  private frame(now: number) {
    const dt = Math.min(0.05, (now - this.last) / 1000);
    this.last = now;
    const panning = this.keyPan.dx !== 0 || this.keyPan.dy !== 0;
    const moving = stepSprings(dt) || this.glide != null || panning;
    if (this.glide) this.stepGlide(dt);
    if (panning) this.stepKeyPan(dt);
    for (const t of this.tickers) t(dt);

    const lenses: Lens[] = [];
    for (const p of this.lenses) {
      const L = p.update();
      if (L) lenses.push(L);
    }
    const shapes = this.collectShapes();
    const v = this.view;
    const key =
      shapes.map((s) => `${s.cx.toFixed(1)},${s.cy.toFixed(1)},${s.hw.toFixed(1)},${s.hh.toFixed(1)}`).join(";") +
      "|" + lenses.map((L) => `${L.cx.toFixed(1)},${L.cy.toFixed(1)},${L.hw.toFixed(1)},${L.hh.toFixed(1)},${L.amt.toFixed(3)}`).join(";") +
      "|" + `${v.x.toFixed(2)},${v.y.toFixed(2)},${v.zoom.toFixed(4)}` +
      "|" + Object.values(this.params).join(",") +
      "|" + this.backdropAlpha;
    if (!this.force && key === this.lastKey) {
      if (!moving) this.quiet++;
      return;
    }
    this.quiet = 0;
    this.lastKey = key;
    this.force = false;
    this.renderer.render({ image: this.image, view: v, shapes, lenses, params: this.params, theme: this.theme, backdropAlpha: this.backdropAlpha });
  }
}

/** Frames without change (about a second) before the loop rests, and how often it looks then (ms). */
const QUIET = 60;
const IDLE_POLL = 200;

function rgb(v: string, fallback: string): [number, number, number] {
  const hex = (v.trim() || fallback).replace("#", "");
  const full = hex.length === 3 ? hex.split("").map((c) => c + c).join("") : hex;
  const n = parseInt(full, 16);
  return [((n >> 16) & 255) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255];
}

function readTheme(): Theme {
  const cs = getComputedStyle(document.documentElement);
  return {
    dark: cs.getPropertyValue("--dark").trim() === "1",
    bg: rgb(cs.getPropertyValue("--canvas"), "f6f7f9"),
    surface: rgb(cs.getPropertyValue("--surface"), "fbfbfd"),
  };
}

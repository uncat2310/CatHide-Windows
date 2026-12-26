import { readingScale } from "../lib/long";
import { GlassRenderer } from "./renderer";
import { clamp, stepSprings } from "./spring";
import { rotatedSize, rotatedToSource, sourceToRotated, type CropRect, type Rotation } from "../lib/crop";
import { visibleSize, type SceneImage, type Theme, type View } from "./types";

type Ticker = (dt: number) => void;

/** Drawing tools get the left button; panning is right/middle drag or Space + drag. */
export interface CanvasTool {
  /** Return true to take the gesture (the pointer is then captured until up). */
  down(e: PointerEvent): boolean;
  move(e: PointerEvent): void;
  /** null cancels the live stroke without committing it. */
  up(e: PointerEvent | null): void;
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
const TOP_INSET = 64; // Keep the crop handles below the editor title bar.
/** Height over width above which a picture may be shown as a long screenshot (phones are ~2.2). */
const LONG_ASPECT = 2.5;

/**
 * Drives the frame loop: steps springs, lets controls update, and re-renders the image only when
 * the view changed. The glass over it is the DOM's own (glisse).
 */
export class GlassEngine {
  readonly renderer: GlassRenderer;
  view: View = { x: 0, y: 0, zoom: 1, fit: 1, mode: "fit" };
  image: SceneImage | null = null;
  /** Opacity of the app background around the image (< 1 lets the Acrylic window backdrop show through). */
  private alpha = 1;
  get backdropAlpha() { return this.alpha; }
  set backdropAlpha(value: number) {
    if (value === this.alpha) return;
    this.alpha = value;
    this.force = true;
  }

  private tickers = new Set<Ticker>();
  private viewListeners = new Set<ViewListener>();
  private theme: Theme;
  private _force = true;
  private raf = 0;
  private last = performance.now();
  private bottomInset = 74;
  private glide: { from: View; p: number } | null = null;
  private cleanup: (() => void)[] = [];
  private tool: CanvasTool | null = null;
  private cancelPointer?: () => void;
  private spaceDown = false;

  constructor(private canvas: HTMLCanvasElement) {
    this.renderer = new GlassRenderer(canvas);
    this.theme = readTheme();
    this.resize();

    const ro = new ResizeObserver(() => this.resize());
    ro.observe(canvas);
    const mo = new MutationObserver(() => this.refreshTheme());
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme", "data-system-dark"] });
    this.cleanup.push(() => ro.disconnect(), () => mo.disconnect());
    this.attachPanZoom();

    // Inputs and scene changes request a single frame, coalescing multiple events.
    // Animations schedule their successor, so idle windows need no DOM observer or timer.
    const loop = (now: number) => {
      this.raf = 0;
      this.frame(now);
    };
    this.wake = () => {
      if (!this.raf) this.raf = requestAnimationFrame(loop);
    };
    this.wake();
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
    this.wake = () => {};
    this.cleanup.forEach((f) => f());
  }

  // ---- registration ----
  addTicker(fn: Ticker) {
    this.tickers.add(fn);
    this.wake();
    return () => void this.tickers.delete(fn);
  }
  onView(fn: ViewListener) {
    this.viewListeners.add(fn);
    fn(this.view);
    return () => void this.viewListeners.delete(fn);
  }

  setTool(tool: CanvasTool | null) {
    this.cancelPointer?.();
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
    const reopening = this.image.rot === rot && c.y > 0 && crop.y === 0 && crop.h === 1;
    this.image = { ...this.image, rot, crop };
    this.fit();
    if (reopening && this.isLong()) this.panBy(0, -c.y * visibleSize(this.image)[1] * this.view.zoom);
    this.force = true;
  }

  // ---- image & view ----
  /** A preset on a reading-width long image should start where the user can see it. */
  cropViewport(): CropRect | undefined {
    if (!this.image || !this.isLong()) return;
    const width = visibleSize(this.image)[0] * this.view.zoom;
    const height = visibleSize(this.image)[1] * this.view.zoom;
    const x = Math.max(0, (14 - this.view.x) / width);
    const right = Math.min(1, (this.canvas.clientWidth - 14 - this.view.x) / width);
    const y = Math.max(0, (TOP_INSET + 14 - this.view.y) / height);
    const bottom = Math.min(1, (TOP_INSET + this.viewportHeight() - 14 - this.view.y) / height);
    if (bottom > y && right > x) return { x, y, w: right - x, h: bottom - y };
  }

  restoreView(previous: View) {
    this.glide = null;
    this.view = { ...previous };
    if (this.view.mode === "fit") this.fit();
    else this.emitView();
  }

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
    this.wake();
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

  /**
   * A long screenshot: much taller than wide (a portrait photo or a phone screenshot is not,
   * however short the window), and fitting the width would make it about two screens tall.
   */
  isLong() {
    if (!this.image) return false;
    const [iw, ih] = visibleSize(this.image);
    const captured = this.image.scrollCapture && this.image.rot % 2 === 0;
    const limit = captured ? this.viewportHeight() - 28 : this.viewportHeight() * 2;
    return (captured || ih / Math.max(1, iw) > LONG_ASPECT) && ih * this.longScale() > limit;
  }

  private longScale() {
    const [iw] = visibleSize(this.image!);
    return readingScale(this.canvas.clientWidth, iw, this.image?.originalPerTexel ?? 1);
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
    const z = clamp(zoom, MIN_ZOOM, MAX_ZOOM * (this.image.originalPerTexel ?? 1));
    v.x = cx - ((cx - v.x) * z) / v.zoom;
    v.y = cy - ((cy - v.y) * z) / v.zoom;
    v.zoom = z;
    v.mode = "custom";
    this.emitView();
  }

  /** The WebView crop overlay is a sibling of the canvas. Both use this path. */
  handleWheel(e: WheelEvent) {
    e.preventDefault();
    if (!this.image) return;
    const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? this.viewportHeight() : 1;
    if (this.isLong() && !e.ctrlKey && !e.metaKey) {
      const horizontal = this.image.width * this.image.crop.w * this.view.zoom > this.canvas.clientWidth;
      this.panBy(horizontal ? -e.deltaX * unit : 0, -e.deltaY * unit);
      return;
    }
    const dy = e.deltaY * unit;
    const k = e.ctrlKey && Math.abs(dy) < 32 ? 0.01 : 0.0015;
    this.zoomAt(this.view.zoom * Math.exp(-dy * k), e.clientX, e.clientY);
  }

  navigatePage(key: string) {
    if (!this.isLong()) return false;
    const step = Math.max(44, this.viewportHeight() - 40);
    const offsets: Record<string, number> = { Home: Infinity, End: -Infinity, PageUp: step, PageDown: -step };
    if (!Object.hasOwn(offsets, key)) return false;
    this.panBy(0, offsets[key]);
    return true;
  }

  get pageBounds() {
    return { top: TOP_INSET, bottom: TOP_INSET + this.viewportHeight() };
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
    this.force = true;
    for (const fn of this.viewListeners) fn(this.view);
  }

  // ---- internals ----
  private resize() {
    this.renderer.resize(this.canvas.clientWidth, this.canvas.clientHeight, window.devicePixelRatio);
    if (this.view.mode === "fit") this.fit();
    else {
      const v = this.view;
      if (this.image && this.isLong() && Math.abs(v.zoom - v.fit) < 0.00001) {
        const top = (TOP_INSET + 14 - v.y) / v.zoom;
        this.view = this.fittedView();
        this.panBy(0, -top * this.view.zoom);
      } else {
        v.fit = this.isLong() ? this.longScale() : this.fitScale();
        this.emitView();
      }
    }
    this.force = true;
  }

  private refreshTheme() {
    this.theme = readTheme();
    this.force = true;
  }

  private attachPanZoom() {
    const c = this.canvas;
    let pan: { x: number; y: number } | null = null;
    let pointer: number | null = null;
    const panCursor = () => c.classList.toggle("pan-ready", this.spaceDown && this.view.mode === "custom");
    const down = (e: PointerEvent) => {
      if (pointer !== null) return;
      if (e.button === 0 && !this.spaceDown && this.tool?.down(e)) {
        c.setPointerCapture(e.pointerId);
        pointer = e.pointerId;
        this.wake();
        return;
      }
      // Right / middle drag, or Space + left drag, moves the picture: one zoomed in, or a long
      // screenshot (taller than the window even fitted). A picture that fits stays centred.
      if ((this.view.mode === "fit" && !this.isLong()) || !(e.button === 1 || e.button === 2 || (e.button === 0 && this.spaceDown))) return;
      e.preventDefault();
      c.setPointerCapture(e.pointerId);
      pointer = e.pointerId;
      pan = { x: e.clientX, y: e.clientY };
      c.classList.add("panning");
    };
    const move = (e: PointerEvent) => {
      if (pointer !== null && pointer !== e.pointerId) return;
      if (pointer !== null && !pan) {
        this.tool?.move(e);
        this.wake();
      } else if (pan) {
        this.panBy(e.clientX - pan.x, e.clientY - pan.y);
        pan = { x: e.clientX, y: e.clientY };
      }
      this.tool?.hover(this.spaceDown || pan ? null : e);
    };
    const leave = () => this.tool?.hover(null);
    const up = (e?: PointerEvent) => {
      if (pointer === null || (e && e.pointerId !== pointer)) return;
      const id = pointer;
      pointer = null;
      if (c.hasPointerCapture(id)) c.releasePointerCapture(id);
      const commit = e?.type === "pointerup";
      if (!pan) this.tool?.up(commit ? e : null);
      pan = null;
      c.classList.remove("panning");
      if (!commit) leave();
    };
    this.cancelPointer = up;
    const blur = () => {
      this.spaceDown = false;
      this.setKeyPan(0, 0, false);
      panCursor();
      up();
      leave();
    };
    const wheel = (e: WheelEvent) => this.handleWheel(e);
    const menu = (e: MouseEvent) => e.preventDefault();
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape" && e.type === "keydown" && pointer !== null) {
        e.preventDefault();
        up();
        return;
      }
      if (e.key !== " " || (!this.spaceDown && (e.target as HTMLElement)?.closest?.("input, textarea, button"))) return;
      e.preventDefault();
      this.spaceDown = e.type === "keydown";
      panCursor();
    };
    c.addEventListener("pointerdown", down);
    c.addEventListener("pointermove", move);
    c.addEventListener("pointerup", up);
    c.addEventListener("pointercancel", up);
    c.addEventListener("lostpointercapture", up);
    window.addEventListener("blur", blur);
    c.addEventListener("pointerleave", leave);
    c.addEventListener("wheel", wheel, { passive: false });
    c.addEventListener("contextmenu", menu);
    window.addEventListener("keydown", key);
    window.addEventListener("keyup", key);
    this.cleanup.push(() => {
      up();
      this.cancelPointer = undefined;
      c.removeEventListener("pointerdown", down);
      c.removeEventListener("pointermove", move);
      c.removeEventListener("pointerup", up);
      c.removeEventListener("pointercancel", up);
      c.removeEventListener("lostpointercapture", up);
      window.removeEventListener("blur", blur);
      c.removeEventListener("pointerleave", leave);
      c.removeEventListener("wheel", wheel);
      c.removeEventListener("contextmenu", menu);
      window.removeEventListener("keydown", key);
      window.removeEventListener("keyup", key);
    });
  }

  private frame(now: number) {
    const dt = clamp((now - this.last) / 1000, 0, 0.05);
    this.last = now;
    const panning = this.keyPan.dx !== 0 || this.keyPan.dy !== 0;
    const moving = stepSprings(dt) || this.glide != null || panning;
    if (this.glide) this.stepGlide(dt);
    if (panning) this.stepKeyPan(dt);
    for (const t of this.tickers) t(dt);

    if (moving) this.wake();
    if (!this.force) return;
    this.force = false;
    this.renderer.render({ image: this.image, view: this.view, theme: this.theme, backdropAlpha: this.backdropAlpha });
  }
}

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

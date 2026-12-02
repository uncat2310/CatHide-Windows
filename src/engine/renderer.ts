import { bindTexture, compileShader, freeTarget, linkProgram, makeTarget, makeTexture, type Program, type Target } from "./gl";
import { FS_BLUR, FS_GLASS, FS_LENS, FS_SCENE, MAX_LENSES, MAX_SHAPES, VS } from "./shaders";
import { visibleSize, type GlassParams, type GlassShape, type Lens, type SceneImage, type Theme, type View } from "./types";

export interface Frame {
  image: SceneImage | null;
  view: View;
  shapes: GlassShape[];
  lenses: Lens[];
  params: GlassParams;
  theme: Theme;
  backdropAlpha: number;
}

/** Owns the WebGL2 context and draws one frame of image + glass. Knows nothing about the DOM. */
export class GlassRenderer {
  readonly gl: WebGL2RenderingContext;
  readonly maxTextureSize: number;
  private progs: Record<"scene" | "blur" | "glass" | "lens", Program>;
  private targets: { A: Target; B: Target; C: Target } | null = null;
  /** Glass output for the lens pass; only allocated while a lens is showing. */
  private lensSrc: Target | null = null;
  private dpr = 1;
  private rects = new Float32Array(MAX_SHAPES * 4);
  private rx = new Float32Array(MAX_SHAPES * 4);
  private lr = new Float32Array(MAX_LENSES * 4);
  private lp = new Float32Array(MAX_LENSES * 4);
  private dummy: WebGLTexture;

  constructor(private canvas: HTMLCanvasElement) {
    // Alpha channel kept (straight, not premultiplied) so the window backdrop can show through the background.
    const gl = canvas.getContext("webgl2", { antialias: false, alpha: true, premultipliedAlpha: false, depth: false, stencil: false });
    if (!gl) throw new Error("WebGL2 is not available");
    this.gl = gl;
    // Long screenshots need a long side; the pixel budget (fitScale) keeps memory as before.
    this.maxTextureSize = Math.min(gl.getParameter(gl.MAX_TEXTURE_SIZE), 16384);
    const vs = compileShader(gl, gl.VERTEX_SHADER, VS);
    this.progs = {
      scene: linkProgram(gl, vs, FS_SCENE),
      blur: linkProgram(gl, vs, FS_BLUR),
      glass: linkProgram(gl, vs, FS_GLASS),
      lens: linkProgram(gl, vs, FS_LENS),
    };
    gl.bindVertexArray(gl.createVertexArray());
    this.dummy = makeTexture(gl, 1, 1);
  }

  /** Size the drawing buffer to the canvas' CSS size × devicePixelRatio (capped at 2). */
  resize(cssWidth: number, cssHeight: number, devicePixelRatio: number) {
    const gl = this.gl;
    this.dpr = Math.min(devicePixelRatio || 1, 2);
    const W = Math.max(1, Math.round(cssWidth * this.dpr));
    const H = Math.max(1, Math.round(cssHeight * this.dpr));
    if (this.targets && this.canvas.width === W && this.canvas.height === H) return;
    this.canvas.width = W;
    this.canvas.height = H;
    if (this.targets) Object.values(this.targets).forEach((t) => freeTarget(gl, t));
    freeTarget(gl, this.lensSrc);
    this.lensSrc = null;
    const hw = Math.max(1, W >> 1);
    const hh = Math.max(1, H >> 1);
    this.targets = { A: makeTarget(gl, W, H), B: makeTarget(gl, hw, hh), C: makeTarget(gl, hw, hh) };
  }

  /** Upload a decoded image as a mipmapped texture. */
  createImageTexture(src: TexImageSource): WebGLTexture {
    const gl = this.gl;
    const t = gl.createTexture()!;
    gl.bindTexture(gl.TEXTURE_2D, t);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE, src);
    gl.generateMipmap(gl.TEXTURE_2D);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    return t;
  }

  deleteTexture(t: WebGLTexture) {
    this.gl.deleteTexture(t);
  }

  render(f: Frame) {
    const gl = this.gl;
    const T = this.targets;
    if (!T) return;
    const W = this.canvas.width;
    const H = this.canvas.height;
    const dpr = this.dpr;
    const p = f.params;
    const dark = f.theme.dark ? 1 : 0;

    // 1. image → A
    let u = this.use(T.A, this.progs.scene);
    gl.uniform2f(u.uRes, W, H);
    this.bind(0, f.image ? f.image.tex : this.dummy, u.uImg);
    gl.uniform1f(u.uHasImg, f.image ? 1 : 0);
    const [vw, vh] = f.image ? visibleSize(f.image) : [1, 1];
    gl.uniform2f(u.uVis, vw, vh);
    gl.uniform2f(u.uTex, f.image?.width ?? 1, f.image?.height ?? 1);
    gl.uniform1f(u.uRot, f.image?.rot ?? 0);
    const c = f.image?.crop ?? { x: 0, y: 0, w: 1, h: 1 };
    gl.uniform4f(u.uCrop, c.x, c.y, c.w, c.h);
    gl.uniform2f(u.uPan, f.view.x * dpr, f.view.y * dpr);
    gl.uniform1f(u.uZoom, f.view.zoom * dpr);
    gl.uniform3fv(u.uBg, f.image ? f.theme.bg : f.theme.surface);
    gl.uniform1f(u.uDpr, dpr);
    gl.uniform1f(u.uDark, dark);
    gl.uniform1f(u.uBgA, f.backdropAlpha);
    gl.drawArrays(gl.TRIANGLES, 0, 3);

    // 2. blur A → C (separable iterations at half resolution). A wide blur takes more iterations of
    // short steps rather than long steps, which would leave a comb of copies behind sharp edges.
    const iters = Math.min(8, Math.max(2, Math.ceil((p.blur / 5) ** 2)));
    const st = (p.blur * dpr) / 3.2 / Math.sqrt(iters / 2);
    const passes: [Target, Target, number, number][] = [[T.A, T.B, st / W, 0], [T.B, T.C, 0, st / H]];
    for (let i = 1; i < iters; i++) passes.push([T.C, T.B, st / W, 0], [T.B, T.C, 0, st / H]);
    for (const [s, d, x, y] of passes) {
      u = this.use(d, this.progs.blur);
      this.bind(0, s.t, u.uSrc);
      gl.uniform2f(u.uOut, d.w, d.h);
      gl.uniform2f(u.uStep, x, y);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    }

    // 3. glass panels → screen, or → lensSrc when a lens needs the result as its input
    const lenses = f.lenses.slice(0, MAX_LENSES);
    if (lenses.length) this.lensSrc ??= makeTarget(gl, W, H);
    else if (this.lensSrc) {
      freeTarget(gl, this.lensSrc);
      this.lensSrc = null;
    }
    u = this.use(this.lensSrc, this.progs.glass);
    gl.uniform2f(u.uRes, W, H);
    this.bind(0, T.A.t, u.uSharp);
    this.bind(1, T.C.t, u.uBlur);
    const shapes = f.shapes.slice(0, MAX_SHAPES);
    this.rects.fill(0);
    this.rx.fill(0);
    shapes.forEach((s, i) => {
      const r = Math.min(s.radius, s.hw, s.hh);
      this.rects.set([s.cx * dpr, s.cy * dpr, s.hw * dpr, s.hh * dpr], i * 4);
      this.rx.set([r * dpr, s.frost, s.shadow, 0], i * 4);
    });
    gl.uniform4fv(u.uRects, this.rects);
    gl.uniform4fv(u.uRX, this.rx);
    gl.uniform1i(u.uCount, shapes.length);
    gl.uniform1f(u.uK, p.merge * dpr);
    gl.uniform1f(u.uRefract, p.refract);
    gl.uniform1f(u.uBezel, p.bezel);
    gl.uniform1f(u.uCA, p.ca);
    gl.uniform1f(u.uSpec, p.spec);
    gl.uniform1f(u.uTint, p.tint);
    gl.uniform1f(u.uDark, dark);
    gl.uniform1f(u.uDpr, dpr);
    gl.uniform1f(u.uSat, p.sat);
    gl.uniform3fv(u.uTintColor, f.theme.dark ? [0.07, 0.08, 0.1] : [1, 1, 1]);
    gl.drawArrays(gl.TRIANGLES, 0, 3);

    // 4. lenses → screen
    if (!this.lensSrc) return;
    u = this.use(null, this.progs.lens);
    gl.uniform2f(u.uRes, W, H);
    this.bind(0, this.lensSrc.t, u.uSrc);
    this.lr.fill(0);
    this.lp.fill(0);
    lenses.forEach((L, i) => {
      this.lr.set([L.cx * dpr, L.cy * dpr, L.hw * dpr, L.hh * dpr], i * 4);
      this.lp.set([Math.min(L.hw, L.hh) * dpr, L.amt, L.zoom, 0], i * 4);
    });
    gl.uniform4fv(u.uL, this.lr);
    gl.uniform4fv(u.uLP, this.lp);
    gl.uniform1i(u.uLN, lenses.length);
    gl.uniform1f(u.uDpr, dpr);
    gl.uniform1f(u.uRefract, p.refract || 14);
    gl.uniform1f(u.uCA, p.ca);
    gl.uniform1f(u.uSpec, p.spec);
    gl.uniform1f(u.uDark, dark);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }

  // ---- helpers ----
  private use(target: Target | null, prog: Program) {
    const gl = this.gl;
    gl.bindFramebuffer(gl.FRAMEBUFFER, target ? target.f : null);
    gl.viewport(0, 0, target ? target.w : this.canvas.width, target ? target.h : this.canvas.height);
    gl.useProgram(prog.p);
    return prog.u;
  }

  private bind(unit: number, t: WebGLTexture, loc: WebGLUniformLocation | null) {
    bindTexture(this.gl, unit, t, loc);
  }
}

import { bindTexture, compileShader, linkProgram, makeTexture, type Program } from "./gl";
import { FS_SCENE, VS } from "./shaders";
import { visibleSize, type SceneImage, type Theme, type View } from "./types";

export interface Frame {
  image: SceneImage | null;
  view: View;
  theme: Theme;
  backdropAlpha: number;
}

/** Owns the WebGL2 context and draws one frame: the image on its mat. Knows nothing about the DOM. */
export class GlassRenderer {
  readonly gl: WebGL2RenderingContext;
  readonly maxTextureSize: number;
  detail?: (frame: Frame, viewport: number) => { tex: WebGLTexture; start: number; span: number } | null;
  visibleStrip: { tex: WebGLTexture; start: number; span: number } | null = null;
  private scene: Program;
  private dpr = 1;
  private dummy: WebGLTexture;

  constructor(private canvas: HTMLCanvasElement) {
    // Alpha channel kept (straight, not premultiplied) so the window backdrop can show through the background.
    const gl = canvas.getContext("webgl2", { antialias: false, alpha: true, premultipliedAlpha: false, depth: false, stencil: false });
    if (!gl) throw new Error("WebGL2 is not available");
    this.gl = gl;
    // Long screenshots need a long side; the pixel budget (fitScale) keeps memory as before.
    this.maxTextureSize = Math.min(gl.getParameter(gl.MAX_TEXTURE_SIZE), 16384);
    this.scene = linkProgram(gl, compileShader(gl, gl.VERTEX_SHADER, VS), FS_SCENE);
    gl.bindVertexArray(gl.createVertexArray());
    this.dummy = makeTexture(gl, 1, 1);
  }

  /** Size the drawing buffer to the canvas' CSS size × devicePixelRatio (capped at 2). */
  resize(cssWidth: number, cssHeight: number, devicePixelRatio: number) {
    this.dpr = Math.min(devicePixelRatio || 1, 2);
    const W = Math.max(1, Math.round(cssWidth * this.dpr));
    const H = Math.max(1, Math.round(cssHeight * this.dpr));
    if (this.canvas.width === W && this.canvas.height === H) return;
    this.canvas.width = W;
    this.canvas.height = H;
  }

  /** Export reads level zero only. A live strip also needs its zoom levels. */
  createImageTexture(src: TexImageSource, mipmaps = true, reuse?: WebGLTexture): WebGLTexture {
    const gl = this.gl;
    const t = reuse ?? gl.createTexture();
    if (!t) throw new Error("无法分配图像纹理");
    gl.bindTexture(gl.TEXTURE_2D, t);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
    if (reuse) {
      gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, gl.RGBA, gl.UNSIGNED_BYTE, src);
    } else {
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE, src);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, mipmaps ? gl.LINEAR_MIPMAP_LINEAR : gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    }
    if (mipmaps) gl.generateMipmap(gl.TEXTURE_2D);
    return t;
  }

  deleteTexture(t: WebGLTexture) {
    this.gl.deleteTexture(t);
  }

  render(f: Frame) {
    const gl = this.gl;
    const W = this.canvas.width;
    const H = this.canvas.height;
    const dpr = this.dpr;
    const dark = f.theme.dark ? 1 : 0;

    const detail = this.detail?.(f, this.canvas.clientHeight);
    this.visibleStrip = detail ?? null;
    const u = this.use(this.scene);
    gl.uniform2f(u.uRes, W, H);
    this.bind(0, detail?.tex ?? f.image?.tex ?? this.dummy, u.uImg);
    gl.uniform1f(u.uHasImg, f.image ? 1 : 0);
    const [vw, vh] = f.image ? visibleSize(f.image) : [1, 1];
    gl.uniform2f(u.uVis, vw, vh);
    // Keep scene geometry and hit testing in overview coordinates. Only change the texture UVs.
    gl.uniform2f(u.uTex, f.image?.width ?? 1, (f.image?.height ?? 1) * (detail?.span ?? 1));
    gl.uniform1f(u.uRot, f.image?.rot ?? 0);
    const c = f.image?.crop ?? { x: 0, y: 0, w: 1, h: 1 };
    gl.uniform4f(u.uCrop, c.x, detail ? (c.y - detail.start) / detail.span : c.y, c.w, c.h);
    gl.uniform2f(u.uPan, f.view.x * dpr, f.view.y * dpr);
    gl.uniform1f(u.uZoom, f.view.zoom * dpr);
    gl.uniform3fv(u.uBg, f.image ? f.theme.bg : f.theme.surface);
    gl.uniform1f(u.uDpr, dpr);
    gl.uniform1f(u.uDark, dark);
    gl.uniform1f(u.uBgA, f.backdropAlpha);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }

  // ---- helpers ----
  private use(prog: Program) {
    const gl = this.gl;
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.viewport(0, 0, this.canvas.width, this.canvas.height);
    gl.useProgram(prog.p);
    return prog.u;
  }

  private bind(unit: number, t: WebGLTexture, loc: WebGLUniformLocation | null) {
    bindTexture(this.gl, unit, t, loc);
  }
}

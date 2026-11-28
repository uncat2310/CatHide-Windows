import { blockSize, blurRadius, solidGray, sourceKey, specKey, type EffectSpec, type Stroke } from "../lib/strokes";
import { bindTexture, compileShader, freeTarget, linkProgram, makeTarget, type Program, type Target } from "./gl";
import { VS } from "./shaders";

/**
 * GPU version of MosaicRenderer.renderStrokes: the image is composited stroke run by stroke run.
 * Each run of consecutive strokes sharing a source (an effect spec, or the original for the
 * eraser) is rasterised into a mask, then `result = mix(result, source, mask)`.
 * All textures keep the image's top row at v = 0 (same convention as the scene pass).
 */

const FS_HEAD = `#version 300 es
precision highp float;
out vec4 o;
uniform vec2 uOut;
vec2 UV(){ return gl_FragCoord.xy / uOut; }
`;

const FS_COPY = FS_HEAD + `uniform sampler2D uSrc; void main(){ o = texture(uSrc, UV()); }`;

// CIPixellate: every block takes the colour at its centre.
const FS_PIXELATE = FS_HEAD + `
uniform sampler2D uSrc; uniform float uBlock;
void main(){
  vec2 c = (floor(gl_FragCoord.xy / uBlock) + 0.5) * uBlock;
  o = textureLod(uSrc, clamp(c, vec2(0.5), uOut - 0.5) / uOut, 0.0);
}`;

// Separable Gaussian (CIGaussianBlur radius ≈ sigma), edges clamped like clampedToExtent().
const FS_BLUR = FS_HEAD + `
uniform sampler2D uSrc; uniform vec2 uDir; uniform float uSigma;
void main(){
  vec2 uv = UV();
  float n = min(ceil(3.0 * uSigma), 48.0);
  float step_ = max(1.0, 3.0 * uSigma / 48.0);
  vec4 acc = vec4(0.0); float wsum = 0.0;
  for (float i = -48.0; i <= 48.0; i += 1.0) {
    if (abs(i) > n) continue;
    float x = i * step_;
    float w = exp(-x * x / (2.0 * uSigma * uSigma));
    acc += texture(uSrc, uv + uDir * x / uOut) * w;
    wsum += w;
  }
  o = acc / wsum;
}`;

const FS_SOLID = FS_HEAD + `uniform float uGray; void main(){ o = vec4(vec3(uGray), 1.0); }`;

const FS_BLEND = FS_HEAD + `
uniform sampler2D uBase, uSrc, uMask;
void main(){
  vec2 uv = UV();
  o = mix(texture(uBase, uv), texture(uSrc, uv), texture(uMask, uv).r);
}`;

// One instance per segment (round caps) or rectangle; coverage accumulated with MAX blending.
const VS_STROKE = `#version 300 es
layout(location = 0) in vec4 aSeg;   // x0 y0 x1 y1 (target px, y down)
layout(location = 1) in float aR;    // radius in px; < 0 = rectangle given by the two corners
uniform vec2 uOut;
out vec4 vSeg; out float vR;
void main(){
  int k = gl_VertexID % 6;
  vec2 q = vec2((k == 1 || k == 2 || k == 4) ? 1.0 : 0.0, (k == 2 || k == 4 || k == 5) ? 1.0 : 0.0);
  float pad = max(aR, 0.0) + 2.0;
  vec2 lo = min(aSeg.xy, aSeg.zw) - pad, hi = max(aSeg.xy, aSeg.zw) + pad;
  vec2 p = mix(lo, hi, q);
  gl_Position = vec4(p / uOut * 2.0 - 1.0, 0.0, 1.0);
  vSeg = aSeg; vR = aR;
}`;
const FS_STROKE = `#version 300 es
precision highp float;
in vec4 vSeg; in float vR;
out vec4 o;
void main(){
  vec2 p = gl_FragCoord.xy;
  float d;
  if (vR < 0.0) {
    vec2 lo = min(vSeg.xy, vSeg.zw), hi = max(vSeg.xy, vSeg.zw);
    vec2 c = (lo + hi) * 0.5, h = (hi - lo) * 0.5;
    vec2 q = abs(p - c) - h;
    d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0);
  } else {
    vec2 a = vSeg.xy, b = vSeg.zw, pa = p - a, ba = b - a;
    float t = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-6), 0.0, 1.0);
    d = length(pa - ba * t) - vR;
  }
  o = vec4(clamp(0.5 - d, 0.0, 1.0));
}`;


/** Long side of the on-screen working copy (the Mac app previews at 2048). */
const WORK_MAX = 2560;

export class MaskCompositor {
  private progs: Record<"copy" | "pixelate" | "blur" | "solid" | "blend" | "stroke", Program>;
  private vao: WebGLVertexArrayObject;
  private buf: WebGLBuffer;
  private empty: WebGLVertexArrayObject;

  // Current image
  private src: WebGLTexture | null = null;
  private origW = 1;
  private origH = 1;
  private w = 1;
  private h = 1;
  private base: Target | null = null;
  private live: Target | null = null;
  private mask: Target | null = null;
  private effects = new Map<string, Target>();
  private hasLive = false;

  constructor(private gl: WebGL2RenderingContext) {
    const vs = compileShader(gl, gl.VERTEX_SHADER, VS);
    this.progs = {
      copy: linkProgram(gl, vs, FS_COPY),
      pixelate: linkProgram(gl, vs, FS_PIXELATE),
      blur: linkProgram(gl, vs, FS_BLUR),
      solid: linkProgram(gl, vs, FS_SOLID),
      blend: linkProgram(gl, vs, FS_BLEND),
      stroke: linkProgram(gl, compileShader(gl, gl.VERTEX_SHADER, VS_STROKE), FS_STROKE),
    };
    this.empty = gl.createVertexArray()!;
    this.vao = gl.createVertexArray()!;
    this.buf = gl.createBuffer()!;
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buf);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 4, gl.FLOAT, false, 20, 0);
    gl.vertexAttribDivisor(0, 1);
    gl.enableVertexAttribArray(1);
    gl.vertexAttribPointer(1, 1, gl.FLOAT, false, 20, 16);
    gl.vertexAttribDivisor(1, 1);
    gl.bindVertexArray(this.empty);
  }

  /** Switch to another image. `origW/H` are the original pixel size strokes are stored in. */
  setSource(tex: WebGLTexture | null, texW: number, texH: number, origW: number, origH: number) {
    this.disposeImage();
    this.src = tex;
    if (!tex) return;
    this.origW = origW;
    this.origH = origH;
    const s = Math.min(1, WORK_MAX / Math.max(texW, texH));
    this.w = Math.max(1, Math.round(texW * s));
    this.h = Math.max(1, Math.round(texH * s));
    // Only the committed result stays allocated; the working buffers come and go (memory).
    this.base = this.target(this.w, this.h);
  }

  /** Texture to show: the live composite while drawing, else the committed one. */
  get display(): WebGLTexture | null {
    if (!this.src) return null;
    return (this.hasLive ? this.live : this.base)!.t;
  }

  /** Re-render all committed strokes (after undo / redo / clear / switching image). */
  renderAll(strokes: Stroke[]) {
    if (!this.src || !this.base) return;
    this.dropLive();
    const scratch = this.target(this.w, this.h);
    const mask = this.target(this.w, this.h, true);
    const out = this.composite(strokes, this.w, this.h, this.src, this.origW, this.origH, this.effects, this.base, scratch, mask);
    this.free(out === this.base ? scratch : this.base);
    this.free(mask);
    this.base = out;
    this.mip(this.base);
  }

  /** Preview one in-progress stroke on top of the committed result. */
  renderLive(stroke: Stroke | null) {
    if (!this.src || !this.base) return;
    if (!stroke) {
      this.dropLive();
      return;
    }
    this.mask ??= this.target(this.w, this.h, true);
    this.live ??= this.target(this.w, this.h);
    this.strokeRunInto(this.mask, [stroke], this.w / this.origW);
    this.blend(this.base, this.sourceFor(stroke, this.w, this.h, this.src, this.origW, this.origH, this.effects), this.mask!, this.live!);
    this.mip(this.live!);
    this.hasLive = true;
  }

  /** The in-progress stroke was committed: its live result becomes the committed base. */
  commitLive() {
    if (!this.hasLive) return;
    [this.base, this.live] = [this.live, this.base];
    this.dropLive();
  }

  /** Free the in-progress stroke's buffers. */
  private dropLive() {
    this.free(this.live);
    this.free(this.mask);
    this.live = this.mask = null;
    this.hasLive = false;
  }

  /** Mipmaps so the composite stays smooth when shown zoomed out. */
  private mip(t: Target) {
    const gl = this.gl;
    gl.bindTexture(gl.TEXTURE_2D, t.t);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
    gl.generateMipmap(gl.TEXTURE_2D);
  }

  /**
   * Render any image at its full texture resolution for export. Returns RGBA rows, top row
   * first. Uses temporary textures so the on-screen state is untouched.
   */
  renderFull(img: { tex: WebGLTexture; texWidth: number; texHeight: number; width: number; height: number }, strokes: Stroke[]): Uint8Array {
    const gl = this.gl;
    const { texWidth: texW, texHeight: texH } = img;
    const effects = new Map<string, Target>();
    const a = this.target(texW, texH);
    const b = this.target(texW, texH);
    const m = this.target(texW, texH, true);
    try {
      const out = this.composite(strokes, texW, texH, img.tex, img.width, img.height, effects, a, b, m);
      const px = new Uint8Array(texW * texH * 4);
      gl.bindFramebuffer(gl.FRAMEBUFFER, out.f);
      gl.readPixels(0, 0, texW, texH, gl.RGBA, gl.UNSIGNED_BYTE, px);
      return px;
    } finally {
      [a, b, m, ...effects.values()].forEach((t) => this.free(t));
    }
  }

  dispose() {
    this.disposeImage();
  }

  // ---------------------------------------------------------------------------------------------

  private composite(strokes: Stroke[], w: number, h: number, src: WebGLTexture, origW: number, origH: number, effects: Map<string, Target>, a: Target, b: Target, m: Target): Target {
    this.pass(a, this.progs.copy, (u) => this.bind(0, src, u.uSrc));
    const scale = w / origW;
    let cur = a;
    let other = b;
    for (let i = 0; i < strokes.length; ) {
      const key = sourceKey(strokes[i]);
      let j = i + 1;
      while (j < strokes.length && sourceKey(strokes[j]) === key) j++;
      this.strokeRunInto(m, strokes.slice(i, j), scale);
      this.blend(cur, this.sourceFor(strokes[i], w, h, src, origW, origH, effects), m, other);
      [cur, other] = [other, cur];
      i = j;
    }
    return cur;
  }

  private sourceFor(s: Stroke, w: number, h: number, src: WebGLTexture, origW: number, origH: number, effects: Map<string, Target>): WebGLTexture {
    if (s.tool === "eraser") return src;
    const spec: EffectSpec = { effect: s.effect, granularity: s.granularity };
    const key = specKey(spec);
    let t = effects.get(key);
    if (!t) {
      t = this.makeEffect(spec, w, h, src, origW, origH);
      effects.set(key, t);
    }
    return t.t;
  }

  private makeEffect(spec: EffectSpec, w: number, h: number, src: WebGLTexture, origW: number, origH: number): Target {
    const out = this.target(w, h);
    const scale = w / origW;
    if (spec.effect === "mosaic") {
      const b = Math.max(2, blockSize(spec.granularity, origW, origH) * scale);
      this.pass(out, this.progs.pixelate, (u) => {
        this.bind(0, src, u.uSrc);
        this.gl.uniform1f(u.uBlock, b);
      });
    } else if (spec.effect === "blur") {
      const sigma = Math.max(1.5, blurRadius(spec.granularity, origW, origH) * scale);
      const tmp = this.target(w, h);
      this.pass(tmp, this.progs.blur, (u) => {
        this.bind(0, src, u.uSrc);
        this.gl.uniform2f(u.uDir, 1, 0);
        this.gl.uniform1f(u.uSigma, sigma);
      });
      this.pass(out, this.progs.blur, (u) => {
        this.bind(0, tmp.t, u.uSrc);
        this.gl.uniform2f(u.uDir, 0, 1);
        this.gl.uniform1f(u.uSigma, sigma);
      });
      this.free(tmp);
    } else {
      this.pass(out, this.progs.solid, (u) => this.gl.uniform1f(u.uGray, solidGray(spec.granularity)));
    }
    return out;
  }

  /** Rasterise strokes (in original px) into the mask at `scale`. */
  private strokeRunInto(m: Target, strokes: Stroke[], scale: number) {
    const gl = this.gl;
    const data: number[] = [];
    for (const s of strokes) {
      if (s.rect) {
        const { x, y, w, h } = s.rect;
        data.push(x * scale, y * scale, (x + w) * scale, (y + h) * scale, -1);
        continue;
      }
      const r = Math.max(0.5, (s.diameter * scale) / 2);
      const pts = s.points;
      if (pts.length === 1) data.push(pts[0][0] * scale, pts[0][1] * scale, pts[0][0] * scale, pts[0][1] * scale, r);
      for (let i = 1; i < pts.length; i++) {
        data.push(pts[i - 1][0] * scale, pts[i - 1][1] * scale, pts[i][0] * scale, pts[i][1] * scale, r);
      }
    }
    gl.bindFramebuffer(gl.FRAMEBUFFER, m.f);
    gl.viewport(0, 0, m.w, m.h);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    if (!data.length) return;
    const prog = this.progs.stroke;
    gl.useProgram(prog.p);
    gl.uniform2f(prog.u.uOut, m.w, m.h);
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buf);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(data), gl.DYNAMIC_DRAW);
    gl.enable(gl.BLEND);
    gl.blendEquation(gl.MAX);
    gl.blendFunc(gl.ONE, gl.ONE);
    gl.drawArraysInstanced(gl.TRIANGLES, 0, 6, data.length / 5);
    gl.disable(gl.BLEND);
    gl.blendEquation(gl.FUNC_ADD);
    gl.bindVertexArray(this.empty);
  }

  private blend(base: Target, src: WebGLTexture, m: Target, out: Target) {
    this.pass(out, this.progs.blend, (u) => {
      this.bind(0, base.t, u.uBase);
      this.bind(1, src, u.uSrc);
      this.bind(2, m.t, u.uMask);
    });
  }

  private pass(out: Target, prog: Program, setup: (u: Program["u"]) => void) {
    const gl = this.gl;
    gl.bindVertexArray(this.empty);
    gl.bindFramebuffer(gl.FRAMEBUFFER, out.f);
    gl.viewport(0, 0, out.w, out.h);
    gl.useProgram(prog.p);
    gl.uniform2f(prog.u.uOut, out.w, out.h);
    setup(prog.u);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }

  private bind(unit: number, t: WebGLTexture, loc: WebGLUniformLocation | null) {
    bindTexture(this.gl, unit, t, loc);
  }

  private target(w: number, h: number, red = false) {
    return makeTarget(this.gl, w, h, red);
  }

  private free(t: Target | null) {
    freeTarget(this.gl, t);
  }

  private disposeImage() {
    [this.base, this.live, this.mask, ...this.effects.values()].forEach((t) => this.free(t));
    this.effects.clear();
    this.base = this.live = this.mask = null;
    this.hasLive = false;
  }
}

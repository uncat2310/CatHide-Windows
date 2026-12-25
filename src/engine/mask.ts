import { inkRgb } from "../lib/model";
import { StrokeVertices, blockSize, blurRadius, isInk, solidGray, specKey, strokeLayers, type StrokeLayers, type EffectSpec, type Stroke } from "../lib/strokes";
import { bindTexture, compileShader, freeTarget, linkProgram, makeTarget, type Program, type Target } from "./gl";
import { VS } from "./shaders";

/**
 * GPU version of MosaicRenderer.renderStrokes: the image is composited stroke run by stroke run.
 * Each run of consecutive strokes sharing a source (an effect spec, or the original for the
 * eraser) is rasterised into a mask, then `result = mix(result, source, mask)`. Ink (画笔 / 箭头)
 * stays above masking. Later erasers cut the same path through both layers.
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
uniform sampler2D uSrc; uniform float uBlock, uTop;
void main(){
  vec2 origin = vec2(0.0, uTop);
  vec2 c = (floor((gl_FragCoord.xy + origin) / uBlock) + 0.5) * uBlock - origin;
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

const FS_INK = FS_HEAD + `
uniform sampler2D uBase, uMask; uniform vec3 uColor;
void main(){
  vec2 uv = UV();
  o = mix(texture(uBase, uv), vec4(uColor, 1.0), texture(uMask, uv).r);
}`;

const FS_SOLID = FS_HEAD + `uniform float uGray; void main(){ o = vec4(vec3(uGray), 1.0); }`;

const FS_BLEND = FS_HEAD + `
uniform sampler2D uBase, uSrc, uMask;
void main(){
  vec2 uv = UV();
  o = mix(texture(uBase, uv), texture(uSrc, uv), texture(uMask, uv).r);
}`;

// One instance per segment (round caps), rectangle or arrowhead; coverage accumulated with MAX
// blending. Points are target px, y down.
const VS_STROKE = `#version 300 es
layout(location = 0) in vec4 aSeg;   // x0 y0 x1 y1
layout(location = 1) in vec4 aExt;   // x2 y2 radius/notch kind (0 segment, 1 rectangle, 2 arrowhead)
uniform vec2 uOut;
out vec4 vSeg; out vec4 vExt;
void main(){
  int k = gl_VertexID % 6;
  vec2 q = vec2((k == 1 || k == 2 || k == 4) ? 1.0 : 0.0, (k == 2 || k == 4 || k == 5) ? 1.0 : 0.0);
  float pad = (aExt.w == 0.0 ? aExt.z : 0.0) + 2.0;
  vec2 lo = min(aSeg.xy, aSeg.zw), hi = max(aSeg.xy, aSeg.zw);
  if (aExt.w == 2.0) { lo = min(lo, aExt.xy); hi = max(hi, aExt.xy); }
  vec2 p = mix(lo - pad, hi + pad, q);
  gl_Position = vec4(p / uOut * 2.0 - 1.0, 0.0, 1.0);
  vSeg = aSeg; vExt = aExt;
}`;
const FS_STROKE = `#version 300 es
precision highp float;
in vec4 vSeg; in vec4 vExt;
out vec4 o;
// Two antialiased triangles leave a hairline through their shared edge when
// combined with MAX. Rasterise the four outside edges in a single instance.
float edge(vec2 p, vec2 a, vec2 b) {
  vec2 dir = b - a;
  return dot(p - a, vec2(dir.y, -dir.x)) * inversesqrt(max(dot(dir, dir), 1e-8));
}
float sdHead(vec2 p, vec2 tip, vec2 l, vec2 r, float notch) {
  vec2 base = mix(tip, (l + r) * 0.5, notch);
  float sides = max(edge(p, tip, l), edge(p, r, tip));
  float back = min(edge(p, l, base), edge(p, base, r));
  return max(sides, back);
}
void main(){
  vec2 p = gl_FragCoord.xy;
  float d;
  if (vExt.w == 1.0) {
    vec2 lo = min(vSeg.xy, vSeg.zw), hi = max(vSeg.xy, vSeg.zw);
    vec2 c = (lo + hi) * 0.5, h = (hi - lo) * 0.5;
    vec2 q = abs(p - c) - h;
    d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0);
  } else if (vExt.w == 2.0) {
    d = sdHead(p, vSeg.xy, vSeg.zw, vExt.xy, vExt.z);
  } else {
    vec2 a = vSeg.xy, b = vSeg.zw, pa = p - a, ba = b - a;
    float t = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-6), 0.0, 1.0);
    d = length(pa - ba * t) - vExt.z;
  }
  o = vec4(clamp(0.5 - d, 0.0, 1.0));
}`;

/** Pixels of the on-screen working copy: about 4096 × 4096, so a high-DPI screen shows a
 * screenshot at its own resolution (a 2560 px long side looked soft at 200 % scaling). */
const WORK_PIXELS = 16_000_000;
/** Pixels of the working copy for a long screenshot (sharp enough to read at full width). */
const LONG_WORK_PIXELS = 32_000_000;

export class MaskCompositor {
  private progs: Record<"copy" | "pixelate" | "blur" | "solid" | "blend" | "ink" | "stroke", Program>;
  private vao: WebGLVertexArrayObject;
  private buf: WebGLBuffer;
  private vertices = new StrokeVertices();
  private empty: WebGLVertexArrayObject;

  // Current image
  private src: WebGLTexture | null = null;
  private origW = 1;
  private origH = 1;
  // An independently rounded texture width must not move a mark hundreds of rows on tall images.
  private scaleY = 1;
  private sourceTop = 0;
  private w = 1;
  private h = 1;
  private base: Target | null = null;
  /** With ink on the image: the masking alone (base = this + ink), for live mask strokes. */
  private under: Target | null = null;
  private ink: Stroke[][] = [];
  private live: Target | null = null;
  private mask: Target | null = null;
  private effects = new Map<string, Target>();
  private hasLive = false;
  strokes: Stroke[] = [];
  drawing: Stroke | null = null;
  /** Extra buffer for live mask strokes when ink has to go back on top. */
  private scratch: Target | null = null;

  constructor(private gl: WebGL2RenderingContext) {
    const vs = compileShader(gl, gl.VERTEX_SHADER, VS);
    this.progs = {
      copy: linkProgram(gl, vs, FS_COPY),
      pixelate: linkProgram(gl, vs, FS_PIXELATE),
      blur: linkProgram(gl, vs, FS_BLUR),
      solid: linkProgram(gl, vs, FS_SOLID),
      blend: linkProgram(gl, vs, FS_BLEND),
      ink: linkProgram(gl, vs, FS_INK),
      stroke: linkProgram(gl, compileShader(gl, gl.VERTEX_SHADER, VS_STROKE), FS_STROKE),
    };
    this.empty = gl.createVertexArray()!;
    this.vao = gl.createVertexArray()!;
    this.buf = gl.createBuffer()!;
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buf);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 4, gl.FLOAT, false, 32, 0);
    gl.vertexAttribDivisor(0, 1);
    gl.enableVertexAttribArray(1);
    gl.vertexAttribPointer(1, 4, gl.FLOAT, false, 32, 16);
    gl.vertexAttribDivisor(1, 1);
    gl.bindVertexArray(this.empty);
  }

  /** Switch to another image. `origW/H` are the original pixel size strokes are stored in. */
  setSource(tex: WebGLTexture | null, texW: number, texH: number, origW: number, origH: number, sourceRows = origH, top = 0) {
    this.disposeImage();
    this.src = tex;
    if (!tex) return;
    this.origW = origW;
    this.origH = origH;
    // A long screenshot gets a pixel budget instead of a long side: 2560 px down a 20 000 px page
    // would leave it unreadable on screen.
    const long = Math.max(texW, texH) > 2.5 * Math.min(texW, texH);
    const budget = long ? LONG_WORK_PIXELS : WORK_PIXELS;
    const s = Math.min(1, Math.sqrt(budget / Math.max(1, texW * texH)));
    this.w = Math.max(1, Math.round(texW * s));
    this.h = Math.max(1, Math.round(texH * s));
    this.scaleY = this.h / sourceRows;
    this.sourceTop = top;
    // Unedited items display their mipmapped original. Allocate a composite on first edit.
  }

  /** Texture to show: the live composite while drawing, else the committed one. */
  get display(): WebGLTexture | null {
    if (!this.src) return null;
    return (this.hasLive ? this.live : this.base)?.t ?? this.src;
  }

  /** Re-render all committed strokes (after undo / redo / clear / switching image). */
  renderAll(strokes: Stroke[], layers = strokeLayers(strokes)) {
    if (!this.src) return;
    this.dropLive();
    this.free(this.under);
    this.under = null;
    this.strokes = strokes;
    if (!layers.masks.length && !layers.ink.length) {
      this.free(this.base);
      this.base = null;
      this.ink = [];
      for (const target of this.effects.values()) this.free(target);
      this.effects.clear();
      return;
    }
    this.base ??= this.target(this.w, this.h);
    this.ink = layers.ink;
    const scratch = this.target(this.w, this.h);
    const mask = this.target(this.w, this.h, true);
    let out = this.composite(layers.masks, this.w, this.h, this.src, this.origW, this.origH, this.effects, this.base, scratch, mask);
    this.free(out === this.base ? scratch : this.base);
    if (this.ink.length) {
      this.under = out;
      out = this.applyInk(this.ink, out, this.target(this.w, this.h), mask, this.w / this.origW);
    }
    this.free(mask);
    this.base = out;
    this.mip(this.base);
  }

  /** Preview one in-progress stroke on top of the committed result (ink stays above masking). */
  renderLive(stroke: Stroke | null) {
    if (!this.src) return;
    if (!stroke) {
      this.dropLive();
      return;
    }
    if (!this.base) {
      this.base = this.target(this.w, this.h);
      const src = this.src;
      this.pass(this.base, this.progs.copy, (u) => this.bind(0, src, u.uSrc));
    }
    this.drawing = stroke;
    this.mask ??= this.target(this.w, this.h, true);
    this.live ??= this.target(this.w, this.h);
    const scale = this.w / this.origW;
    if (isInk(stroke)) {
      this.applyInk([[stroke]], this.base, this.live, this.mask, scale);
    } else {
      this.strokeRunInto(this.mask, [stroke], scale);
      const from = this.under ?? this.base;
      if (this.ink.length) {
        this.scratch ??= this.target(this.w, this.h);
        this.blend(from.t, this.sourceFor(stroke, this.w, this.h, this.src, this.origW, this.origH, this.effects), this.mask, this.scratch);
        let runs = this.ink;
        if (stroke.tool === "eraser") {
          const last = runs[runs.length - 1];
          runs = last[0].tool === "eraser" ? [...runs.slice(0, -1), [...last, stroke]] : [...runs, [stroke]];
        }
        this.applyInk(runs, this.scratch, this.live, this.mask, scale);
      } else {
        this.blend(from.t, this.sourceFor(stroke, this.w, this.h, this.src, this.origW, this.origH, this.effects), this.mask, this.live);
      }
    }
    this.mip(this.live);
    this.hasLive = true;
  }

  /** Whether `commitLive` can keep the live result (false: re-render with `renderAll`). */
  canCommitLive(stroke: Stroke) {
    return !isInk(stroke) && !this.ink.length;
  }

  /** The in-progress stroke was committed: its live result becomes the committed base. */
  commitLive(next: Stroke[]) {
    if (!this.hasLive) return;
    this.strokes = next;
    [this.base, this.live] = [this.live, this.base];
    this.dropLive();
  }

  /** Free the in-progress stroke's buffers. */
  private dropLive() {
    this.drawing = null;
    this.free(this.live);
    this.free(this.mask);
    this.free(this.scratch);
    this.live = this.mask = this.scratch = null;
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
  renderFull(img: { tex: WebGLTexture; texWidth: number; texHeight: number; width: number; height: number; stripTop?: number }, strokes: Stroke[] | StrokeLayers, pixels?: Uint8Array<ArrayBuffer>): Uint8Array {
    const gl = this.gl;
    const { texWidth: texW, texHeight: texH } = img;
    const { masks, ink } = Array.isArray(strokes) ? strokeLayers(strokes) : strokes;
    const scaleY = img.stripTop === undefined ? texH / img.height : 1;
    const read = () => {
      const px = pixels ?? new Uint8Array(texW * texH * 4);
      gl.readPixels(0, 0, texW, texH, gl.RGBA, gl.UNSIGNED_BYTE, px);
      // readPixels reports errors via GL, not exceptions. Do not export stale
      // pixels or send an unredacted tile to a text recognition provider.
      if (gl.isContextLost() || gl.getError() !== gl.NO_ERROR) throw new Error("图像合成失败，请重试");
      return px;
    };
    // OCR and ordinary exports need only the original RGBA8 texture. Read its level 0
    // directly instead of allocating two full RGBA targets, an R8 mask and a copy pass.
    if (!masks.length && !ink.length) {
      const f = gl.createFramebuffer();
      if (!f) throw new Error("无法读取图片");
      try {
        gl.bindFramebuffer(gl.FRAMEBUFFER, f);
        gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, img.tex, 0);
        if (gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE) throw new Error("无法读取图片");
        return read();
      } finally {
        gl.deleteFramebuffer(f);
      }
    }
    const effects = new Map<string, Target>();
    const temporary: Target[] = [];
    const target = (red = false) => {
      const t = this.target(texW, texH, red);
      temporary.push(t);
      return t;
    };
    try {
      const m = target(true), a = target();
      const top = img.stripTop ?? 0;
      const scale = texW / img.width;
      let out: Target;
      if (!masks.length && scale === 1 && scaleY === 1) {
        out = this.applyInk(ink, { t: img.tex }, a, m, scale, scaleY, top);
      } else {
        const b = target();
        out = this.composite(masks, texW, texH, img.tex, img.width, img.height, effects, a, b, m, scaleY, top);
        if (ink.length) out = this.applyInk(ink, out, out === a ? b : a, m, scale, scaleY, top);
      }
      gl.bindFramebuffer(gl.FRAMEBUFFER, out.f);
      return read();
    } finally {
      for (const t of temporary) this.free(t);
      for (const t of effects.values()) this.free(t);
    }
  }

  dispose() {
    this.disposeImage();
    this.src = null;
    for (const program of Object.values(this.progs)) this.gl.deleteProgram(program.p);
    this.gl.deleteVertexArray(this.vao);
    this.gl.deleteVertexArray(this.empty);
    this.gl.deleteBuffer(this.buf);
  }

  // ---------------------------------------------------------------------------------------------

  private composite(runs: Stroke[][], w: number, h: number, src: WebGLTexture, origW: number, origH: number, effects: Map<string, Target>, a: Target, b: Target, m: Target, scaleY = this.scaleY, top = this.sourceTop): Target {
    const scale = w / origW;
    let cur = a;
    let other = b;
    // A full-resolution first pass can read the original texture directly.
    let input = src;
    if (!runs.length || scale !== 1 || scaleY !== 1) {
      this.pass(a, this.progs.copy, (u) => this.bind(0, src, u.uSrc));
      input = a.t;
    }
    for (const run of runs) {
      this.strokeRunInto(m, run, scale, scaleY, top);
      this.blend(input, this.sourceFor(run[0], w, h, src, origW, origH, effects, top), m, other);
      [cur, other] = [other, cur];
      input = cur.t;
    }
    return cur;
  }

  private sourceFor(s: Stroke, w: number, h: number, src: WebGLTexture, origW: number, origH: number, effects: Map<string, Target>, top = this.sourceTop): WebGLTexture {
    if (s.tool === "eraser") return src;
    const spec: EffectSpec = { effect: s.effect, granularity: s.granularity };
    const key = specKey(spec);
    let t = effects.get(key);
    if (!t) {
      t = this.makeEffect(spec, w, h, src, origW, origH, top);
      effects.set(key, t);
    }
    return t.t;
  }

  private makeEffect(spec: EffectSpec, w: number, h: number, src: WebGLTexture, origW: number, origH: number, top: number): Target {
    const out = spec.effect === "solid" ? this.target(1, 1) : this.target(w, h);
    const scale = w / origW;
    if (spec.effect === "mosaic") {
      const b = Math.max(2, blockSize(spec.granularity, origW, origH) * scale);
      this.pass(out, this.progs.pixelate, (u) => {
        this.bind(0, src, u.uSrc);
        this.gl.uniform1f(u.uBlock, b);
        this.gl.uniform1f(u.uTop, top * scale);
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

  /**
   * Draws the ink layer (see inkLayer) over `from` into `out` (two different targets), run by
   * run: ink in its colour, eraser runs wiping back to `from`. Runs alternate between `out` and a
   * spare so the last one lands in `out`.
   */
  private applyInk(runs: Stroke[][], from: Pick<Target, "t">, out: Target, m: Target, scale: number, scaleY = this.scaleY, top = this.sourceTop): Target {
    const tmp = runs.length > 1 ? this.target(out.w, out.h) : null;
    let cur = from;
    try {
      runs.forEach((run, i) => {
        const dst = (runs.length - 1 - i) % 2 === 0 ? out : tmp!;
        this.strokeRunInto(m, run, scale, scaleY, top);
        if (run[0].tool === "eraser") {
          this.blend(cur.t, from.t, m, dst);
        } else {
          const [r, g, b] = inkRgb(run[0].color);
          this.pass(dst, this.progs.ink, (u) => {
            this.bind(0, cur.t, u.uBase);
            this.bind(1, m.t, u.uMask);
            this.gl.uniform3f(u.uColor, r, g, b);
          });
        }
        cur = dst;
      });
      return out;
    } finally { this.free(tmp); }
  }

  /** Rasterise strokes (in original px) into the mask at `scale`. */
  private strokeRunInto(m: Target, strokes: Stroke[], scale: number, scaleY = this.scaleY, top = this.sourceTop) {
    const gl = this.gl;
    const used = this.vertices.pack(strokes, scale, scaleY, top);
    gl.bindFramebuffer(gl.FRAMEBUFFER, m.f);
    gl.viewport(0, 0, m.w, m.h);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    if (!used) return;
    const prog = this.progs.stroke;
    gl.useProgram(prog.p);
    gl.uniform2f(prog.u.uOut, m.w, m.h);
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buf);
    gl.bufferData(gl.ARRAY_BUFFER, this.vertices.data, gl.DYNAMIC_DRAW, 0, used);
    gl.enable(gl.BLEND);
    gl.blendEquation(gl.MAX);
    gl.blendFunc(gl.ONE, gl.ONE);
    gl.drawArraysInstanced(gl.TRIANGLES, 0, 6, used / 8);
    gl.disable(gl.BLEND);
    gl.blendEquation(gl.FUNC_ADD);
    gl.bindVertexArray(this.empty);
  }

  private blend(base: WebGLTexture, src: WebGLTexture, m: Target, out: Target) {
    this.pass(out, this.progs.blend, (u) => {
      this.bind(0, base, u.uBase);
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
    [this.base, this.under, this.live, this.mask, this.scratch, ...this.effects.values()].forEach((t) => this.free(t));
    this.effects.clear();
    this.ink = [];
    this.strokes = [];
    this.drawing = null;
    this.base = this.under = this.live = this.mask = this.scratch = null;
    this.hasLive = false;
  }
}

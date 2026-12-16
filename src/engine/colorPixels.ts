import { sampleGrid } from "../lib/palette";
import { sampleBounds } from "../lib/crop";
import type { ImageItem } from "../lib/images";
import type { GlassEngine } from "./engine";

// Nearest sampling keeps actual pixel values. WebGL texture row zero is the top of the image.
export function colorPixels(engine: GlassEngine, item: ImageItem, texture: WebGLTexture, point?: PointerEvent) {
  const gl = engine.renderer.gl;
  let { x, y, right, bottom } = sampleBounds(item.texWidth, item.texHeight, item.rotation, item.crop);
  if (point) {
    const q = engine.viewToImage(point.clientX, point.clientY);
    if (q.x < x || q.x >= right || q.y < y || q.y >= bottom) return null;
    const detail = engine.renderer.visibleStrip;
    const v = q.y / item.texHeight;
    if (detail && v >= detail.start && v < detail.start + detail.span) {
      texture = detail.tex;
      x = Math.floor(q.x * item.width / item.texWidth);
      y = Math.floor((v - detail.start) * item.height);
    } else {
      x = Math.floor(q.x);
      y = Math.floor(q.y);
    }
    right = x+1;
    bottom = y+1;
  }
  const w = right-x, h = bottom-y;
  const [nx, ny] = sampleGrid(w, h);
  const read = gl.getParameter(gl.READ_FRAMEBUFFER_BINDING);
  const draw = gl.getParameter(gl.DRAW_FRAMEBUFFER_BINDING);
  const render = gl.getParameter(gl.RENDERBUFFER_BINDING);
  const src = gl.createFramebuffer(), dst = gl.createFramebuffer(), buf = gl.createRenderbuffer();
  try {
    if (!src || !dst || !buf || gl.isContextLost()) throw Error();
    gl.bindFramebuffer(gl.READ_FRAMEBUFFER, src);
    gl.framebufferTexture2D(gl.READ_FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, texture, 0);
    if (gl.checkFramebufferStatus(gl.READ_FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE) throw Error();
    if (w !== nx || h !== ny) {
      gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, dst);
      gl.bindRenderbuffer(gl.RENDERBUFFER, buf);
      gl.renderbufferStorage(gl.RENDERBUFFER, gl.RGBA8, nx, ny);
      gl.framebufferRenderbuffer(gl.DRAW_FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.RENDERBUFFER, buf);
      if (gl.checkFramebufferStatus(gl.DRAW_FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE) throw Error();
      gl.blitFramebuffer(x, y, right, bottom, 0, 0, nx, ny, gl.COLOR_BUFFER_BIT, gl.NEAREST);
      gl.bindFramebuffer(gl.READ_FRAMEBUFFER, dst);
      x = y = 0;
    }
    const pixels = new Uint8Array(nx*ny*4);
    gl.readPixels(x, y, nx, ny, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
    return pixels;
  } finally {
    gl.bindFramebuffer(gl.READ_FRAMEBUFFER, read);
    gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, draw);
    gl.bindRenderbuffer(gl.RENDERBUFFER, render);
    gl.deleteRenderbuffer(buf);
    gl.deleteFramebuffer(dst);
    gl.deleteFramebuffer(src);
  }
}

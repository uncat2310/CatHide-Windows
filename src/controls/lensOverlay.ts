import type { Lens } from "../engine/types";

const SVG_NS = "http://www.w3.org/2000/svg";
/** Largest sideways shift at the rim, in CSS px, at full lens strength. */
const MAX_SHIFT = 9;
let nextId = 0;

/**
 * DOM half of a lens: a clipped, magnified copy of a control's content (labels, track) that
 * sits exactly over the WebGL lens, while the original content under it is masked out.
 *
 * Like Apple's Liquid Glass, the copy is refracted, not just enlarged: an SVG displacement
 * filter bends it more and more toward the rim (a convex edge). The displacement map is drawn for the
 * lens's own rounded shape and redrawn only when that shape changes size.
 */
export class LensOverlay {
  readonly clone: HTMLElement;
  private ov: HTMLDivElement;
  private active = false;
  private svg: SVGSVGElement;
  private map: SVGFEImageElement;
  private shift: SVGFEDisplacementMapElement;
  private mapSize = "";

  constructor(private src: HTMLElement, parent: HTMLElement) {
    this.ov = document.createElement("div");
    this.ov.className = "lens-ov";
    this.ov.setAttribute("aria-hidden", "true");
    this.clone = src.cloneNode(true) as HTMLElement;
    this.clone.classList.add("lens-clone");
    this.ov.appendChild(this.clone);
    parent.appendChild(this.ov);

    const id = `lens-refract-${nextId++}`;
    this.svg = document.createElementNS(SVG_NS, "svg");
    this.svg.setAttribute("aria-hidden", "true");
    this.svg.style.cssText = "position:absolute;width:0;height:0;overflow:hidden";
    const filter = document.createElementNS(SVG_NS, "filter");
    filter.id = id;
    for (const [k, v] of [["x", "0"], ["y", "0"], ["width", "1"], ["height", "1"], ["filterUnits", "objectBoundingBox"], ["primitiveUnits", "userSpaceOnUse"], ["color-interpolation-filters", "sRGB"]]) {
      filter.setAttribute(k, v);
    }
    this.map = document.createElementNS(SVG_NS, "feImage");
    this.map.setAttribute("result", "map");
    this.map.setAttribute("preserveAspectRatio", "none");
    filter.appendChild(this.map);
    // One displacement for the whole copy: splitting it per colour channel would add the
    // channels' alpha three times over and thicken the text. (The WebGL lens below adds the
    // colour fringe on the rim.)
    const d = document.createElementNS(SVG_NS, "feDisplacementMap");
    d.setAttribute("in", "SourceGraphic");
    d.setAttribute("in2", "map");
    d.setAttribute("xChannelSelector", "R");
    d.setAttribute("yChannelSelector", "G");
    filter.appendChild(d);
    this.shift = d;
    const defs = document.createElementNS(SVG_NS, "defs");
    defs.appendChild(filter);
    this.svg.appendChild(defs);
    parent.appendChild(this.svg);
    this.ov.style.filter = `url(#${id})`;
  }

  sync() {
    this.clone.innerHTML = this.src.innerHTML;
  }

  update(L: Lens | null) {
    if (!L) {
      if (this.active) {
        this.ov.style.opacity = "0";
        this.src.style.maskImage = "";
        this.src.style.webkitMaskImage = "";
        this.active = false;
      }
      return;
    }
    this.active = true;
    const sr = this.src.getBoundingClientRect();
    const left = L.cx - L.hw;
    const top = L.cy - L.hh;
    const w = 2 * L.hw;
    const h = 2 * L.hh;
    const s = this.ov.style;
    s.opacity = L.amt.toFixed(3);
    s.left = `${left}px`;
    s.top = `${top}px`;
    s.width = `${w}px`;
    s.height = `${h}px`;
    s.borderRadius = `${Math.min(L.hw, L.hh)}px`;
    const c = this.clone.style;
    c.left = `${sr.left - left}px`;
    c.top = `${sr.top - top}px`;
    c.width = `${sr.width}px`;
    c.height = `${sr.height}px`;
    c.transformOrigin = `${L.cx - sr.left}px ${L.cy - sr.top}px`;
    c.transform = `scale(${L.zoom.toFixed(3)})`;
    const x1 = left - sr.left;
    const x2 = x1 + w;
    const a = (1 - L.amt).toFixed(3);
    const m = `linear-gradient(90deg,#000 ${x1}px,rgba(0,0,0,${a}) ${x1 + 3}px,rgba(0,0,0,${a}) ${x2 - 3}px,#000 ${x2}px)`;
    this.src.style.maskImage = m;
    this.src.style.webkitMaskImage = m;
    this.refract(w, h, L.amt);
  }

  /** Keeps the displacement map in step with the lens shape, and the bend with its strength. */
  private refract(w: number, h: number, amt: number) {
    // While the lens pops out the stretched map is close enough; redraw once it has settled.
    const key = `${Math.round(w / 3)}x${Math.round(h / 3)}`;
    if (!this.mapSize || (amt > 0.97 && key !== this.mapSize)) {
      this.mapSize = key;
      this.map.setAttribute("href", displacementMap(w, h));
    }
    this.map.setAttribute("width", `${w}`);
    this.map.setAttribute("height", `${h}`);
    // A small lens bends less (the full bend would smear a 13 px label).
    const size = Math.min(1, Math.max(0.35, h / 80));
    this.shift.setAttribute("scale", (2 * MAX_SHIFT * amt * size).toFixed(2));
  }

  destroy() {
    this.ov.remove();
    this.svg.remove();
    this.src.style.maskImage = "";
    this.src.style.webkitMaskImage = "";
  }
}

/**
 * Displacement map for a capsule of w × h CSS px (red = x, green = y, 0.5 = no shift): near the
 * rim each point shows what lies further in, more steeply the closer to the edge, like light
 * bending through the curved edge of a glass drop. The flat middle stays undistorted.
 */
function displacementMap(w: number, h: number): string {
  const k = 2; // map pixels per CSS px
  const W = Math.max(2, Math.round(w * k));
  const H = Math.max(2, Math.round(h * k));
  const canvas = document.createElement("canvas");
  canvas.width = W;
  canvas.height = H;
  const g = canvas.getContext("2d")!;
  const img = g.createImageData(W, H);
  const bx = w / 2;
  const by = h / 2;
  const r = Math.min(bx, by);
  const bevel = Math.max(r * 0.7, 1); // width of the curved rim
  for (let j = 0; j < H; j++) {
    for (let i = 0; i < W; i++) {
      const px = (i + 0.5) / k - bx;
      const py = (j + 0.5) / k - by;
      // Rounded-box distance and its outward normal.
      const qx = Math.abs(px) - bx + r;
      const qy = Math.abs(py) - by + r;
      let nx: number;
      let ny: number;
      let d: number;
      if (qx > 0 && qy > 0) {
        const len = Math.hypot(qx, qy) || 1;
        d = len - r;
        nx = (qx / len) * Math.sign(px);
        ny = (qy / len) * Math.sign(py);
      } else if (qx > qy) {
        d = qx - r;
        nx = Math.sign(px);
        ny = 0;
      } else {
        d = qy - r;
        nx = 0;
        ny = Math.sign(py);
      }
      const t = Math.min(1, Math.max(0, -d / bevel));
      const bend = (1 - t) * (1 - t); // 1 at the rim, 0 once inside the flat part
      // Sample inward: shift by -normal, as a fraction of the filter scale (±0.5 range).
      const o = (j * W + i) * 4;
      img.data[o] = Math.round(128 - nx * bend * 127);
      img.data[o + 1] = Math.round(128 - ny * bend * 127);
      img.data[o + 2] = 128;
      img.data[o + 3] = 255;
    }
  }
  g.putImageData(img, 0, 0);
  return canvas.toDataURL();
}

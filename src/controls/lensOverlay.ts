import type { Lens } from "../engine/types";

/**
 * DOM half of a lens: a clipped, magnified copy of a control's content (labels, track) that
 * sits exactly over the WebGL lens, while the original content under it is masked out.
 */
export class LensOverlay {
  readonly clone: HTMLElement;
  private ov: HTMLDivElement;
  private active = false;

  constructor(private src: HTMLElement, parent: HTMLElement) {
    this.ov = document.createElement("div");
    this.ov.className = "lens-ov";
    this.ov.setAttribute("aria-hidden", "true");
    this.clone = src.cloneNode(true) as HTMLElement;
    this.clone.classList.add("lens-clone");
    this.ov.appendChild(this.clone);
    parent.appendChild(this.ov);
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
  }

  destroy() {
    this.ov.remove();
    this.src.style.maskImage = "";
    this.src.style.webkitMaskImage = "";
  }
}

import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";

const DELAY = 420;

/**
 * App-wide tooltip for any element with `data-tip`: a small Acrylic label that fades in under
 * the element after a short hover, instead of the WebView's legacy system tooltip. glisse's
 * toolbar buttons name themselves with `title`; that moves to `data-tip` as soon as it is set,
 * so they get the same label and no system one.
 */
export function TooltipLayer() {
  const [tip, setTip] = useState<{ text: string; x: number; y: number; below: boolean } | null>(null);
  const timer = useRef(0);
  const current = useRef<Element | null>(null);

  useEffect(() => {
    const hide = () => {
      clearTimeout(timer.current);
      current.current = null;
      setTip(null);
    };
    // A toolbar button's name moves to data-tip as soon as it is set (also when it changes while
    // hovered, e.g. the theme button's), so no system tooltip shows; a shown label follows it.
    const untitle = (el: Element) => {
      el.setAttribute("data-tip", el.getAttribute("title")!);
      el.removeAttribute("title");
      if (el === current.current) setTip((t) => t && { ...t, text: el.getAttribute("data-tip")! });
    };
    document.querySelectorAll(".lg-toolbar-item[title]").forEach(untitle);
    const titles = new MutationObserver((records) => {
      for (const r of records) {
        if (r.type === "attributes") {
          const el = r.target as Element;
          if (el.hasAttribute("title") && el.matches(".lg-toolbar-item")) untitle(el);
        } else {
          for (const n of r.addedNodes) {
            if (!(n instanceof Element)) continue;
            if (n.matches(".lg-toolbar-item[title]")) untitle(n);
            n.querySelectorAll(".lg-toolbar-item[title]").forEach(untitle);
          }
        }
      }
    });
    titles.observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ["title"] });
    const over = (e: PointerEvent) => {
      const el = (e.target as Element | null)?.closest?.("[data-tip]") ?? null;
      if (el === current.current) return;
      hide();
      if (!el) return;
      current.current = el;
      timer.current = window.setTimeout(() => {
        const text = el.getAttribute("data-tip");
        if (!text || !el.isConnected) return;
        const r = el.getBoundingClientRect();
        const below = r.bottom + 40 < window.innerHeight;
        setTip({ text, x: r.left + r.width / 2, y: below ? r.bottom + 8 : r.top - 8, below });
      }, DELAY);
    };
    window.addEventListener("pointerover", over);
    window.addEventListener("pointerdown", hide, true);
    window.addEventListener("keydown", hide);
    window.addEventListener("wheel", hide, { passive: true });
    window.addEventListener("blur", hide);
    return () => {
      window.removeEventListener("pointerover", over);
      window.removeEventListener("pointerdown", hide, true);
      window.removeEventListener("keydown", hide);
      window.removeEventListener("wheel", hide);
      window.removeEventListener("blur", hide);
      titles.disconnect();
      clearTimeout(timer.current);
    };
  }, []);

  if (!tip) return null;
  return createPortal(
    <div
      className={tip.below ? "tooltip below" : "tooltip above"}
      role="tooltip"
      style={{ left: tip.x, top: tip.y }}
      ref={(el) => {
        // keep inside the window horizontally
        if (!el) return;
        const r = el.getBoundingClientRect();
        const shift = Math.min(0, window.innerWidth - 8 - r.right) || Math.max(0, 8 - r.left);
        if (shift) el.style.marginLeft = `${shift}px`;
      }}
    >
      {tip.text}
    </div>,
    document.body,
  );
}

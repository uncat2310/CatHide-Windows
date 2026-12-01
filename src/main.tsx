import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import "./styles.css";

// .soft-scroll shows its scrollbar only while it scrolls (and a moment after).
const timers = new WeakMap<Element, number>();
window.addEventListener(
  "scroll",
  (e) => {
    const el = e.target;
    if (!(el instanceof Element) || !el.classList.contains("soft-scroll")) return;
    // Chromium doesn't repaint a scrollbar when only its style changes: re-lay it out in the
    // same frame (scrollTop is kept, nothing moves on screen).
    const repaint = () => {
      const h = el as HTMLElement;
      h.style.overflowY = "hidden";
      void h.offsetHeight;
      h.style.overflowY = "";
    };
    if (!el.classList.contains("scrolling")) {
      el.classList.add("scrolling");
      repaint();
    }
    clearTimeout(timers.get(el));
    timers.set(
      el,
      window.setTimeout(() => {
        el.classList.remove("scrolling");
        repaint();
      }, 900),
    );
  },
  true,
);

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);

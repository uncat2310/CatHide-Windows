import { lazy, StrictMode, Suspense } from "react";
import { createRoot } from "react-dom/client";
import "./styles.css";

// Resolve OS appearance once per window, including the editor-free popups.
const scheme = matchMedia("(prefers-color-scheme: dark)");
const followSystem = () => document.documentElement.toggleAttribute("data-system-dark", scheme.matches);
followSystem();
scheme.addEventListener("change", followSystem);

// Each window loads only its own code: the 划词 popup and the 长截图 window open faster and use
// less memory without the editor.
const App = lazy(() => import("./App"));
const Popup = lazy(() => import("./components/Popup").then((m) => ({ default: m.Popup })));
const LongShot = lazy(() => import("./components/LongShot").then((m) => ({ default: m.LongShot })));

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

// 划词翻译's small window loads the same page at #popup.
const label = (window as { __TAURI_INTERNALS__?: { metadata?: { currentWindow?: { label?: string } } } }).__TAURI_INTERNALS__?.metadata?.currentWindow?.label;
const popup = location.hash === "#popup" || label === "popup";
const long = location.hash === "#long" || label === "long";
if (popup) document.documentElement.classList.add("popup-page");
if (long) document.documentElement.classList.add("long-page");
// The small windows follow the app's own light / dark choice, as the main window does (the
// 长截图 window's Acrylic too): at start from what the app saved, then whenever it changes ("ui-theme").
if (popup || long) {
  const apply = (theme: string | null) => {
    const fixed = theme === "light" || theme === "dark" ? theme : null;
    if (fixed) document.documentElement.setAttribute("data-theme", fixed);
    else document.documentElement.removeAttribute("data-theme");
    void import("@tauri-apps/api/core").then(({ invoke }) => invoke("set_window_theme", { theme: fixed })).catch(() => undefined);
  };
  try {
    apply(localStorage.getItem("catHide.appearance"));
  } catch {
    /* follow the system */
  }
  void import("@tauri-apps/api/event").then(({ listen }) => listen<string>("ui-theme", (e) => apply(e.payload))).catch(() => undefined);
}
createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Suspense fallback={null}>{popup ? <Popup /> : long ? <LongShot /> : <App />}</Suspense>
  </StrictMode>,
);

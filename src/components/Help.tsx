import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";

/**
 * A small "?" beside a setting: click (or hover) shows a short explanation in a bubble; a click
 * anywhere else or Esc closes it. Keeps the settings themselves to one line.
 */
export function Help({ children }: { children: React.ReactNode }) {
  const [open, setOpen] = useState(false);
  const [at, setAt] = useState<{ x: number; y: number; below: boolean } | null>(null);
  const btn = useRef<HTMLButtonElement>(null);
  const show = () => {
    const r = btn.current?.getBoundingClientRect();
    if (!r) return;
    const below = r.top < 200;
    setAt({ x: Math.min(Math.max(r.left + r.width / 2, 150), window.innerWidth - 150), y: below ? r.bottom + 8 : r.top - 8, below });
    setOpen(true);
  };
  useEffect(() => {
    if (!open) return;
    const close = (e: Event) => {
      if (e instanceof KeyboardEvent) {
        if (e.key !== "Escape") return;
        // Esc closes just the bubble, not the dialog around it.
        e.preventDefault();
        e.stopImmediatePropagation();
        setOpen(false);
      } else if (!btn.current?.contains(e.target as Node)) setOpen(false);
    };
    // Scrolling what the "?" sits in moves it away from its bubble; other scrolling doesn't matter.
    const scrolled = (e: Event) => {
      if (e.target instanceof Node && e.target.contains(btn.current)) setOpen(false);
    };
    window.addEventListener("pointerdown", close, true);
    window.addEventListener("keydown", close, true);
    window.addEventListener("scroll", scrolled, true);
    return () => {
      window.removeEventListener("pointerdown", close, true);
      window.removeEventListener("keydown", close, true);
      window.removeEventListener("scroll", scrolled, true);
    };
  }, [open]);
  return (
    <>
      <button
        ref={btn}
        type="button"
        className={open ? "help-q on" : "help-q"}
        aria-label="说明"
        aria-expanded={open}
        onClick={(e) => {
          e.preventDefault();
          e.stopPropagation();
          if (open) setOpen(false);
          else show();
        }}
      >
        ?
      </button>
      {open &&
        at &&
        // On the page itself: a dialog's glass (backdrop-filter) would otherwise become what the
        // fixed position is measured from, and clip the bubble.
        createPortal(
          <span className={at.below ? "help-pop below" : "help-pop"} role="tooltip" style={{ left: at.x, top: at.y }}>
            {children}
          </span>,
          document.body,
        )}
    </>
  );
}

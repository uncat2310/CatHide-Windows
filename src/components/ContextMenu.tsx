import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { useDismiss } from "./useDismiss";

/**
 * Windows 11–style context menu: frosted panel rendered on the top layer (portal to <body>),
 * opened at the pointer and kept inside the window. Closes on outside click, Escape or blur.
 */
export function ContextMenu({ x, y, onClose, children }: { x: number; y: number; onClose: () => void; children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ left: x, top: y });

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const { width, height } = el.getBoundingClientRect();
    // Prefer opening upward (the Dock sits at the bottom of the window).
    const top = y - height - 6 >= 8 ? y - height - 6 : Math.min(y + 6, window.innerHeight - height - 8);
    const left = Math.min(Math.max(8, x), window.innerWidth - width - 8);
    setPos({ left, top });
  }, [x, y]);

  useDismiss(ref, onClose, { onBlur: true });

  return createPortal(
    <div ref={ref} className="ctx-menu" role="menu" style={pos} onContextMenu={(e) => e.preventDefault()}>
      {children}
    </div>,
    document.body,
  );
}

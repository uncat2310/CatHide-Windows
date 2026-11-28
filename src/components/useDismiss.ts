import { useEffect, type RefObject } from "react";

/**
 * Close a popover on a pointer press outside `container` (or its parent when `includeParent`,
 * so the toggle button doesn't reopen it), on Escape, and optionally when the window loses focus.
 */
export function useDismiss(ref: RefObject<HTMLElement | null>, onClose: () => void, opts: { includeParent?: boolean; onBlur?: boolean } = {}) {
  const { includeParent = false, onBlur = false } = opts;
  useEffect(() => {
    const down = (e: PointerEvent) => {
      const box = includeParent ? ref.current?.parentElement : ref.current;
      if (!box?.contains(e.target as Node)) onClose();
    };
    const key = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("pointerdown", down, true);
    window.addEventListener("keydown", key);
    if (onBlur) window.addEventListener("blur", onClose);
    return () => {
      window.removeEventListener("pointerdown", down, true);
      window.removeEventListener("keydown", key);
      window.removeEventListener("blur", onClose);
    };
  }, [ref, onClose, includeParent, onBlur]);
}

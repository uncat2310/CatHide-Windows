import { useEffect, useRef } from "react";

/** Keep keyboard navigation in the active sheet, including in WebView2 at its tab boundary. */
export function useDialogFocus<T extends HTMLElement>(initial: string) {
  const ref = useRef<T>(null);
  useEffect(() => {
    const root = ref.current;
    if (!root) return;
    const prior = document.activeElement;
    if (root instanceof HTMLDialogElement) root.showModal();
    (root.querySelector<HTMLElement>(initial) ?? root).focus({ preventScroll: true });

    const tab = (e: KeyboardEvent) => {
      if (e.key !== "Tab" || e.defaultPrevented) return;
      const items = [...root.querySelectorAll<HTMLElement>(
        ":is(button, input, select, textarea, a[href], [tabindex]):not(:disabled, [tabindex='-1'])",
      )].filter(el => el.getClientRects().length);
      const first = items[0], last = items[items.length - 1];
      const current = document.activeElement;
      if (!root.contains(current) || current === root || current === (e.shiftKey ? first : last)) {
        e.preventDefault();
        (e.shiftKey ? last : first)?.focus();
      }
    };
    window.addEventListener("keydown", tab, true);
    return () => {
      window.removeEventListener("keydown", tab, true);
      if (root instanceof HTMLDialogElement) root.close();
      if (prior instanceof HTMLElement && prior.isConnected) prior.focus({ preventScroll: true });
    };
  }, [initial]);
  return ref;
}

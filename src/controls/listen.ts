/** addEventListener that returns its own remover, so controls can collect them for destroy(). */
export function listen<K extends keyof HTMLElementEventMap>(
  el: HTMLElement,
  type: K,
  handler: (e: HTMLElementEventMap[K]) => void,
): () => void {
  el.addEventListener(type, handler);
  return () => el.removeEventListener(type, handler);
}

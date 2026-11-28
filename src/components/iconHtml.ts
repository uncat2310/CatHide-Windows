import type { IconNode } from "lucide";

/**
 * SVG markup for a lucide icon, for the imperative glass controls that build their own DOM.
 * Uses lucide's plain icon data, so no React renderer is needed at runtime.
 */
export function iconHtml(node: IconNode, size = 12, strokeWidth = 2) {
  const body = node
    .map(([tag, attrs]) => `<${tag} ${Object.entries(attrs).map(([k, v]) => `${k}="${v}"`).join(" ")}/>`)
    .join("");
  return (
    `<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" ` +
    `stroke="currentColor" stroke-width="${strokeWidth}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${body}</svg>`
  );
}

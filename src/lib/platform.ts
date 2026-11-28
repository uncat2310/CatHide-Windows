import { isTauri } from "@tauri-apps/api/core";

// `?platform=win` or `?platform=mac` forces a layout when previewing in a browser during development.
const forced = new URLSearchParams(location.search).get("platform");

/** macOS keeps native traffic lights over our title bar; everything else draws its own caption buttons. */
export const isMac = forced ? forced === "mac" : /Mac OS X|Macintosh/.test(navigator.userAgent) && !/Windows/.test(navigator.userAgent);
export const inTauri = isTauri();
/** Show Windows-style minimise / maximise / close buttons. */
export const customCaption = !isMac;
/** Windows build: the window has an Acrylic backdrop, so the app background is drawn semi-transparent. */
export const translucentWindow = inTauri && !isMac;

/** Label for the primary modifier in tooltips. */
export const MOD = isMac ? "⌘" : "Ctrl+";

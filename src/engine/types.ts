import { rotatedSize, type CropRect, type Rotation } from "../lib/crop";

/** A glass panel, in CSS pixels. Radius is clamped to the half-size by the renderer. */
export interface GlassShape {
  cx: number;
  cy: number;
  hw: number;
  hh: number;
  radius: number;
  /** Extra whitening/darkening behind content (0–0.5) so labels stay legible. */
  frost: number;
  /** Drop shadow strength (0 = none, 1 = default). */
  shadow: number;
}

/** A clear "liquid lens" that appears while a thumb or knob is being dragged. */
export interface Lens {
  cx: number;
  cy: number;
  hw: number;
  hh: number;
  /** 0 = invisible, 1 = fully shown. */
  amt: number;
  /** Magnification of what's under the lens. */
  zoom: number;
}

export interface GlassParams {
  refract: number;
  bezel: number;
  blur: number;
  ca: number;
  spec: number;
  merge: number;
  tint: number;
  sat: number;
}

/** Defaults tuned in the browser prototype. */
export const DEFAULT_GLASS: GlassParams = {
  // Liquid rather than frosted: a wide bending rim, little blur, bright specular edges.
  refract: 38,
  bezel: 28,
  // Only the frosted text panels use the blurred copy; bars and menus show the sharp backdrop.
  blur: 12,
  // Just a trace of colour at the edge: over a sharp backdrop more reads as rainbow fringes.
  ca: 0.022,
  spec: 1,
  // 0 = every glass panel keeps its own clean outline. Above 0, nearby panels flow into each other
  // (the "liquid" merge from the prototype), which stretches capsule ends into droplets in a toolbar.
  merge: 0,
  tint: 0.04,
  sat: 1.3,
};

/** Image placement: screen position of the image's top-left corner and its scale, in CSS px. */
export interface View {
  x: number;
  y: number;
  zoom: number;
  /** Zoom that makes the image fit the open area between the bars. */
  fit: number;
  /** "fit" follows the window size (shown as 适应); "custom" is a fixed zoom. */
  mode: "fit" | "custom";
}

export interface SceneImage {
  tex: WebGLTexture;
  /** Texture size, unrotated. */
  width: number;
  height: number;
  /** Clockwise quarter turns applied when showing. */
  rot: Rotation;
  /** Visible part of the rotated image, normalised. */
  crop: CropRect;
}

/** Size on screen (before zoom) of the rotated, cropped image. */
export function visibleSize(img: SceneImage): [number, number] {
  const [rw, rh] = rotatedSize(img.width, img.height, img.rot);
  return [rw * img.crop.w, rh * img.crop.h];
}

export interface Theme {
  dark: boolean;
  /** Canvas mat behind an open image. */
  bg: [number, number, number];
  /** Home screen background when nothing is open. */
  surface: [number, number, number];
}

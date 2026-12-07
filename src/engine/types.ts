import { rotatedSize, type CropRect, type Rotation } from "../lib/crop";

/** A glass panel on screen, in CSS pixels (centre, half size, corner radius). */
export interface GlassShape {
  cx: number;
  cy: number;
  hw: number;
  hh: number;
  radius: number;
}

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

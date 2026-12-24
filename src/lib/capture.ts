import type { ImageItem } from "./images";
import type { Stroke } from "./strokes";

/** A mark drawn in the screenshot overlay, in the capture's pixels (snip.rs PixelMark). */
interface CaptureMark {
  kind: "pen" | "arrow" | "blur" | "mosaic" | "solid" | "eraser";
  points: [number, number][];
  width: number;
}

/** Matches capture_packet in lib.rs. Never interpret a missing marks payload as a clean shot. */
export function decodeCapture(packet: ArrayBuffer) {
  const end = packet.byteLength - 4;
  if (end <= 0) throw new Error("截图数据不完整");
  const start = end - new DataView(packet).getUint32(end, true);
  if (start < 8) throw new Error("截图数据不完整");
  const meta: unknown = JSON.parse(new TextDecoder().decode(new Uint8Array(packet, start, end - start)));
  const scroll = !Array.isArray(meta) && !!meta && typeof meta === "object" && "scroll" in meta && meta.scroll === true;
  const marks = scroll && "marks" in meta ? meta.marks : meta;
  if (!Array.isArray(marks)) throw new Error("截图标记不完整");
  const strokes = (marks as CaptureMark[]).map((m): Stroke => {
    if (!Number.isFinite(m.width) || m.width <= 0 || !Array.isArray(m.points) || !m.points.length ||
        !m.points.every((p) => Array.isArray(p) && p.length === 2 && p.every(Number.isFinite))) {
      throw new Error("截图标记不完整");
    }
    const path = { diameter: m.width, points: m.points };
    switch (m.kind) {
      case "blur": case "mosaic": case "solid":
        return { ...path, tool: "mosaic", effect: m.kind, granularity: m.kind === "solid" ? "fine" : "medium" };
      case "eraser":
        return { ...path, tool: "eraser", effect: "mosaic", granularity: "medium" };
      case "arrow": case "pen":
        return { ...path, tool: m.kind, effect: "mosaic", granularity: "fine", color: "red" };
      default:
        throw new Error("无法识别截图标记");
    }
  });
  return { png: new Uint8Array(packet, 0, start), strokes, scroll };
}

export function preferredFormat(capture: boolean | undefined, previous: string | null): "png" | "jpeg" {
  return !capture && previous === "jpeg" ? "jpeg" : "png";
}

/** Only trust the native PNG. Even a single cropped row, mask or translation requires rendering. */
export function originalCapture(item: ImageItem, format: "png" | "jpeg", translated: boolean) {
  if (!item.capture || format !== "png" || translated || item.rotation || item.strokes.length) return null;
  const { x, y, w, h } = item.crop;
  return x === 0 && y === 0 && w === 1 && h === 1 ? item.source : null;
}

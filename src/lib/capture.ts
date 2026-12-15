import type { ImageItem } from "./images";
import type { Stroke } from "./strokes";

/** A mark drawn in the screenshot overlay, in the capture's pixels (snip.rs PixelMark). */
interface CaptureMark {
  kind: "pen" | "arrow" | "blur" | "eraser";
  points: [number, number][];
  width: number;
}

/** Matches capture_packet in lib.rs. Never interpret a missing marks payload as a clean shot. */
export function decodeCapture(packet: ArrayBuffer) {
  const end = packet.byteLength - 4;
  if (end <= 0) throw new Error("截图数据不完整");
  const start = end - new DataView(packet).getUint32(end, true);
  if (start < 8) throw new Error("截图数据不完整");
  const marks: CaptureMark[] = JSON.parse(new TextDecoder().decode(new Uint8Array(packet, start, end - start)));
  const strokes: Stroke[] = marks.map((m) =>
    m.kind === "blur"
      ? { tool: "mosaic", diameter: m.width, points: m.points, effect: "blur", granularity: "medium" }
      : m.kind === "eraser"
        ? { tool: "eraser", diameter: m.width, points: m.points, effect: "mosaic", granularity: "medium" }
        : { tool: m.kind, diameter: m.width, points: m.points, effect: "mosaic", granularity: "fine", color: "red" },
  );
  return { png: new Uint8Array(packet, 0, start), strokes };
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

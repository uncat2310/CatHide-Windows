/** The glass lens follows the distance from the original press. Using the
 * absolute pointer position instead makes an off-centre press switch early. */
export function draggedIndex(start: number, dx: number, pitch: number, count: number) {
  if (!(pitch > 0) || count < 1) return start;
  return Math.min(count - 1, Math.max(0, Math.round(start + dx / pitch)));
}

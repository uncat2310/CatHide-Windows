export interface Swatch { rgb: [number, number, number]; percent: number }
export type Format = "HEX" | "RGB" | "HSL";
export type Hex = `#${string}`;

export function hex(rgb: Swatch["rgb"]): Hex {
  return `#${rgb.map(v => v.toString(16).padStart(2, "0")).join("").toUpperCase()}`;
}

export function colorValue(rgb: Swatch["rgb"], format: Format) {
  if (format === "HEX") return hex(rgb);
  if (format === "RGB") return `rgb(${rgb.join(", ")})`;
  const [r, g, b] = rgb.map(v => v / 255);
  const hi = Math.max(r, g, b), lo = Math.min(r, g, b), d = hi - lo;
  const l = (hi + lo) / 2;
  const s = d ? d / (1 - Math.abs(2 * l - 1)) : 0;
  const h = !d ? 0 : hi === r ? (g-b)/d : hi === g ? 2+(b-r)/d : 4+(r-g)/d;
  return `hsl(${Math.round(h * 60 + 360) % 360}, ${(100*s).toFixed(1)}%, ${(100*l).toFixed(1)}%)`;
}

// Sample each pixel for small images. For large ones, avoid a grid locked to
// the pattern of stripes or checkerboards. Mirrors palette::region in Rust.
export function sampleGrid(w: number, h: number): [number, number] {
  const limit = 65536;
  function axis(size: number, budget: number) {
    if (size <= budget) return size;
    for (let count = budget; count > 1; count--) {
      let a = size, b = count;
      while (b) [a, b] = [b, a % b];
      if (a === 1) return count;
    }
    return 1;
  }
  const nx = axis(w, Math.min(limit, Math.max(1, Math.floor(Math.sqrt(limit*w/h)))));
  return [nx, axis(h, Math.floor(limit/nx))];
}

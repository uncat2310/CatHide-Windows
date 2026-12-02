// Carry the original's EXIF (camera, GPS, date…) into an export when the user turns off
// "清除 EXIF". Mirrors MosaicRenderer.encodeImage(stripMetadata: false): orientation is reset to 1
// because rotation is already baked into the pixels.

const EXIF_HEADER = [0x45, 0x78, 0x69, 0x66, 0, 0]; // "Exif\0\0"

/** The raw TIFF-structured EXIF block from a JPEG, PNG or WebP file, or null. */
export function extractExif(file: Uint8Array): Uint8Array | null {
  if (file[0] === 0xff && file[1] === 0xd8) return fromJpeg(file);
  if (ascii(file, 1, 3) === "PNG") return fromChunks(file, 8, "eXIf", true);
  if (ascii(file, 0, 4) === "RIFF" && ascii(file, 8, 4) === "WEBP") return stripHeader(fromChunks(file, 12, "EXIF", false));
  return null;
}

/** Put an EXIF block into freshly encoded JPEG / PNG bytes. */
export function embedExif(out: Uint8Array, format: "png" | "jpeg", exif: Uint8Array): Uint8Array {
  const tiff = withOrientationReset(exif);
  if (format === "jpeg") {
    const len = 2 + EXIF_HEADER.length + tiff.length;
    if (len > 0xffff) return out; // too large for one APP1 segment: export without it
    const seg = new Uint8Array(2 + len);
    seg.set([0xff, 0xe1, len >> 8, len & 0xff, ...EXIF_HEADER]);
    seg.set(tiff, 4 + EXIF_HEADER.length);
    return concat(out.subarray(0, 2), seg, out.subarray(2)); // right after SOI
  }
  // PNG: eXIf chunk right after IHDR (8-byte signature + 25-byte IHDR chunk)
  const at = 8 + 25;
  return concat(out.subarray(0, at), pngChunk("eXIf", tiff), out.subarray(at));
}

// ---------------------------------------------------------------------------------------------

function fromJpeg(f: Uint8Array): Uint8Array | null {
  let i = 2;
  while (i + 4 < f.length && f[i] === 0xff) {
    const marker = f[i + 1];
    if (marker === 0xda || marker === 0xd9) break; // start of scan / end
    const len = (f[i + 2] << 8) | f[i + 3];
    if (marker === 0xe1 && EXIF_HEADER.every((b, k) => f[i + 4 + k] === b)) {
      return f.slice(i + 4 + EXIF_HEADER.length, i + 2 + len);
    }
    i += 2 + len;
  }
  return null;
}

/** PNG chunks are big-endian length + type + data (+ CRC); RIFF chunks are little-endian, no CRC. */
function fromChunks(f: Uint8Array, start: number, type: string, png: boolean): Uint8Array | null {
  const dv = new DataView(f.buffer, f.byteOffset, f.byteLength);
  let i = start;
  while (i + 8 <= f.length) {
    const len = png ? dv.getUint32(i) : dv.getUint32(i + 4, true);
    const t = png ? ascii(f, i + 4, 4) : ascii(f, i, 4);
    if (t === type) return f.slice(i + 8, i + 8 + len);
    i += png ? 12 + len : 8 + len + (len & 1);
  }
  return null;
}

function stripHeader(b: Uint8Array | null) {
  if (b && EXIF_HEADER.every((v, k) => b[k] === v)) return b.slice(EXIF_HEADER.length);
  return b;
}

/** Copy of the TIFF block with IFD0's Orientation (0x0112) set to 1. */
function withOrientationReset(src: Uint8Array): Uint8Array {
  const t = src.slice();
  if (t.length < 8) return t;
  const le = t[0] === 0x49; // "II" little-endian, "MM" big-endian
  const dv = new DataView(t.buffer);
  const ifd = dv.getUint32(4, le);
  if (ifd + 2 > t.length) return t;
  const n = dv.getUint16(ifd, le);
  for (let k = 0; k < n; k++) {
    const e = ifd + 2 + k * 12;
    if (e + 12 > t.length) break;
    if (dv.getUint16(e, le) === 0x0112) dv.setUint16(e + 8, 1, le);
  }
  return t;
}

function pngChunk(type: string, data: Uint8Array) {
  const c = new Uint8Array(12 + data.length);
  const dv = new DataView(c.buffer);
  dv.setUint32(0, data.length);
  for (let k = 0; k < 4; k++) c[4 + k] = type.charCodeAt(k);
  c.set(data, 8);
  dv.setUint32(8 + data.length, crc32(c.subarray(4, 8 + data.length)));
  return c;
}

let crcTable: Uint32Array | null = null;
/** CRC-32 as PNG chunks use it. */
export function crc32(b: Uint8Array) {
  if (!crcTable) {
    crcTable = new Uint32Array(256);
    for (let n = 0; n < 256; n++) {
      let c = n;
      for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
      crcTable[n] = c >>> 0;
    }
  }
  let c = 0xffffffff;
  for (const x of b) c = crcTable[(c ^ x) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

function concat(...parts: Uint8Array[]) {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let o = 0;
  for (const p of parts) {
    out.set(p, o);
    o += p.length;
  }
  return out;
}

function ascii(b: Uint8Array, at: number, n: number) {
  return String.fromCharCode(...b.subarray(at, at + n));
}

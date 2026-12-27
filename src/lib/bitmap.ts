// Share the immutable source, never an edited image. A strip preview may close
// while a separate export is still reading the same pixels.
interface Decode {
  image: Promise<ImageBitmap>;
  readers: number;
}
const decodes = new WeakMap<Blob, Decode>();
let endHandoff: (() => void) | undefined;

/** Each caller releases its own reference. Only a single image moving from
 * thumbnail to texture to detail may wait briefly for the next UI render. */
export async function acquireBitmap(source: Blob) {
  const entry = decodes.get(source) ?? {
    image: createImageBitmap(source, { imageOrientation: "from-image" }), readers: 0,
  };
  decodes.set(source, entry);
  // Take ownership before releasing the previous slot. A different source
  // (rapid page switch) must not keep a second idle bitmap alive.
  entry.readers++;
  endHandoff?.();
  const bitmap = await entry.image.catch(error => {
    if (decodes.get(source) === entry) decodes.delete(source);
    throw error;
  });
  let released = false;
  function drop() {
    if (--entry.readers === 0) {
      decodes.delete(source);
      bitmap.close();
    }
  }
  function release(handoff = false) {
    if (released) return;
    released = true;
    if (!handoff || entry.readers > 1) return drop();
    endHandoff?.();
    const timer = setTimeout(finish, 500);
    function finish() {
      clearTimeout(timer);
      endHandoff = undefined;
      drop();
    }
    endHandoff = finish;
  }
  return { bitmap, release };
}

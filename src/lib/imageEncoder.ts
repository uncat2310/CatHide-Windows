import Encoder from "./imageEncoder.worker?worker&inline";

// WebView2 can defer a main-thread canvas encode until the next idle slot.
// Reuse workers across a batch or JPEG quality search, releasing them when idle.
const idle: Worker[] = [];
let release: number | undefined;

export async function imageBlob(canvas: OffscreenCanvas, options: ImageEncodeOptions): Promise<Blob> {
  let worker: Worker | undefined, image: ImageBitmap | undefined, timeout: number | undefined;
  try {
    // A snapshot keeps the source intact for retries and compression comparisons.
    const snapshot = image = await createImageBitmap(canvas);
    const encoder = worker = idle.pop() ?? new Encoder();
    const blob = await new Promise<Blob>((resolve, reject) => {
      timeout = window.setTimeout(reject, 30_000);
      encoder.onmessage = e => e.data instanceof Blob && e.data.size ? resolve(e.data) : reject();
      encoder.onerror = e => { e.preventDefault(); reject(); };
      encoder.onmessageerror = reject;
      encoder.postMessage({ image: snapshot, options }, [snapshot]);
    });
    encoder.onmessage = encoder.onerror = encoder.onmessageerror = null;
    idle.push(encoder);
    clearTimeout(release);
    release = window.setTimeout(() => idle.splice(0).forEach(w => w.terminate()), 3000);
    return blob;
  } catch {
    worker?.terminate();
    return canvas.convertToBlob(options);
  } finally {
    clearTimeout(timeout);
    image?.close();
  }
}

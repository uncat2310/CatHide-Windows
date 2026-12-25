self.onmessage = async ({ data: { image, options } }: MessageEvent<{image: ImageBitmap; options: ImageEncodeOptions}>) => {
  const out = new OffscreenCanvas(image.width, image.height);
  try {
    out.getContext("bitmaprenderer")!.transferFromImageBitmap(image);
    self.postMessage(await out.convertToBlob(options));
  } catch {
    self.postMessage(null);
  } finally {
    image.close();
    out.width = 0;
  }
};

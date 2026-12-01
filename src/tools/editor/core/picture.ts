/**
 * A picture file made ready to draw on a canvas.
 *
 * `img.decode()` in WebView2 refuses large pictures with EncodingError, from
 * about 35–50 megapixels depending on how much memory the page holds
 * (measured 2026-12-01: a 12600 × 8610 PNG never opened, 8550 × 5904 opened
 * once in three). `createImageBitmap` decodes the same files every time, so
 * it comes first. SVG has no bitmap decoder and takes the element route.
 */
export type Picture = ImageBitmap | HTMLImageElement

export async function loadPicture(url: string): Promise<Picture> {
  const response = await fetch(url)
  if (!response.ok) throw new Error(`cannot read the picture (HTTP ${response.status})`)
  const blob = await response.blob()
  try {
    return await createImageBitmap(blob)
  } catch {
    const img = new Image()
    img.crossOrigin = 'anonymous'
    img.src = url
    await img.decode()
    return img
  }
}

export function pictureSize(p: Picture): { w: number; h: number } {
  return p instanceof HTMLImageElement ? { w: p.naturalWidth, h: p.naturalHeight } : { w: p.width, h: p.height }
}

/** Frees a bitmap's pixels at once instead of at the next garbage collection. */
export function dropPicture(p: Picture): void {
  if (!(p instanceof HTMLImageElement)) p.close()
}

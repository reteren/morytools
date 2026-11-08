// Image > Delete color (author, mory3): a colour picked on the picture and
// every shade of it within a tolerance is erased from the active layer.
import type { Mask } from './mask'

export type Rgb = [number, number, number]

/**
 * `src` (straight RGBA, the layer at `ox, oy` in the document) with `color`
 * erased: a pixel within `tolerance` (0..255, the largest channel difference)
 * goes fully transparent, and a short soft band past it fades out so the cut
 * has no jagged rim. Only inside `selection` (document-sized) when given.
 * Returns how many pixels changed.
 */
export function deleteColor(src: ImageData, ox: number, oy: number, color: Rgb, tolerance: number, selection?: Mask | null): number {
  const d = src.data
  const tol = Math.max(0, Math.min(255, tolerance))
  const soft = Math.max(1, tol * 0.25)
  const [r, g, b] = color
  let changed = 0
  for (let y = 0, p = 0; y < src.height; y++) {
    const dy = y + oy
    for (let x = 0; x < src.width; x++, p += 4) {
      const a = d[p + 3]!
      if (a === 0) continue
      const diff = Math.max(Math.abs(d[p]! - r), Math.abs(d[p + 1]! - g), Math.abs(d[p + 2]! - b))
      let cut = diff <= tol ? 1 : 1 - (diff - tol) / soft
      if (cut <= 0) continue
      if (selection) {
        const dx = x + ox
        if (dx < 0 || dy < 0 || dx >= selection.width || dy >= selection.height) continue
        cut *= selection.data[dy * selection.width + dx]! / 255
        if (cut <= 0) continue
      }
      d[p + 3] = Math.round(a * (1 - cut))
      changed++
    }
  }
  return changed
}

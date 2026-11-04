import { magicWand } from './mask'
import type { Mask, Pixels, Rect, WandOptions } from './mask'

export type Color = [number, number, number, number]
export interface FillOptions extends WandOptions {
  opacity: number
  selection?: Mask | null
}
export interface GradientStop {
  offset: number
  color: Color
}
export interface GradientOptions {
  type: 'linear' | 'radial'
  opacity: number
  selection?: Mask | null
  reverse?: boolean
}

function unit(value: number): number {
  return Number.isFinite(value) ? Math.max(0, Math.min(1, value)) : 0
}
function byte(value: number): number {
  return Number.isFinite(value) ? Math.max(0, Math.min(255, value)) : 0
}

function validate(img: Pixels, selection?: Mask | null): void {
  if (
    !Number.isSafeInteger(img.width) ||
    !Number.isSafeInteger(img.height) ||
    img.width < 0 ||
    img.height < 0 ||
    img.data.length !== img.width * img.height * 4
  ) {
    throw new RangeError('Invalid pixel buffer')
  }
  if (
    selection &&
    (selection.width !== img.width ||
      selection.height !== img.height ||
      selection.data.length !== img.width * img.height)
  ) {
    throw new RangeError('Selection dimensions must match the image')
  }
}

/** Straight RGBA source-over, calculated in the stored sRGB channel space. */
function over(data: Uint8ClampedArray, p: number, r: number, g: number, b: number, alpha: number): boolean {
  if (alpha <= 0) return false
  const dr = data[p]!,
    dg = data[p + 1]!,
    db = data[p + 2]!,
    da = data[p + 3]!
  const destination = (da / 255) * (1 - alpha),
    outAlpha = alpha + destination
  data[p] = (r * alpha + dr * destination) / outAlpha
  data[p + 1] = (g * alpha + dg * destination) / outAlpha
  data[p + 2] = (b * alpha + db * destination) / outAlpha
  data[p + 3] = outAlpha * 255
  return data[p] !== dr || data[p + 1] !== dg || data[p + 2] !== db || data[p + 3] !== da
}

/** Matching uses the original pixels; selection clips painting, not flood connectivity. */
export function floodFill(img: Pixels, x: number, y: number, color: Color, options: FillOptions): Rect | null {
  validate(img, options.selection)
  const alpha = (byte(color[3]) / 255) * unit(options.opacity)
  if (alpha === 0) return null
  const mask = magicWand(img, x, y, options),
    selection = options.selection?.data
  const r = byte(color[0]),
    g = byte(color[1]),
    b = byte(color[2])
  let x0 = img.width,
    y0 = img.height,
    x1 = -1,
    y1 = -1
  for (let yy = 0, i = 0; yy < img.height; yy++) {
    for (let xx = 0; xx < img.width; xx++, i++) {
      const coverage = (mask.data[i]! / 255) * (selection ? selection[i]! / 255 : 1)
      if (!over(img.data, i * 4, r, g, b, alpha * coverage)) continue
      x0 = Math.min(x0, xx)
      x1 = Math.max(x1, xx)
      y0 = Math.min(y0, yy)
      y1 = yy
    }
  }
  return x1 < 0 ? null : { x: x0, y: y0, width: x1 - x0 + 1, height: y1 - y0 + 1 }
}

/** Stops are sorted on a copy. Duplicate offsets make a hard transition to the last stop.
 * Samples use pixel centers; a zero-length gradient uses its final color.
 * Returns actual changed bounds, or a zero-size rectangle when nothing changed.
 */
export function gradientFill(
  img: Pixels,
  from: { x: number; y: number },
  to: { x: number; y: number },
  stops: GradientStop[],
  options: GradientOptions,
): Rect {
  validate(img, options.selection)
  const empty = { x: 0, y: 0, width: 0, height: 0 }
  const opacity = unit(options.opacity)
  if (stops.length === 0 || opacity === 0) return empty
  if (![from.x, from.y, to.x, to.y].every(Number.isFinite)) throw new RangeError('Invalid gradient points')
  const sorted = stops
    .map((stop) => ({ offset: unit(stop.offset), color: stop.color.map(byte) as Color }))
    .sort((a, b) => a.offset - b.offset)
  const dx = to.x - from.x,
    dy = to.y - from.y,
    length2 = dx * dx + dy * dy
  const selection = options.selection?.data
  let x0 = img.width,
    y0 = img.height,
    x1 = -1,
    y1 = -1
  for (let y = 0, i = 0; y < img.height; y++) {
    for (let x = 0; x < img.width; x++, i++) {
      const coverage = selection ? selection[i]! / 255 : 1
      if (coverage === 0) continue
      const px = x + 0.5 - from.x,
        py = y + 0.5 - from.y
      let t =
        length2 === 0
          ? 1
          : options.type === 'radial'
            ? Math.sqrt((px * px + py * py) / length2)
            : (px * dx + py * dy) / length2
      t = Math.max(0, Math.min(1, t))
      if (options.reverse) t = 1 - t
      let lo = 0,
        hi = sorted.length
      while (lo < hi) {
        const mid = (lo + hi) >>> 1
        if (sorted[mid]!.offset <= t) lo = mid + 1
        else hi = mid
      }
      const left = sorted[Math.max(0, lo - 1)]!,
        right = sorted[Math.min(sorted.length - 1, lo)]!
      const mix = right.offset > left.offset ? unit((t - left.offset) / (right.offset - left.offset)) : 0
      const a = left.color,
        b = right.color
      const alpha = ((a[3] + (b[3] - a[3]) * mix) / 255) * opacity * coverage
      if (
        !over(
          img.data,
          i * 4,
          a[0] + (b[0] - a[0]) * mix,
          a[1] + (b[1] - a[1]) * mix,
          a[2] + (b[2] - a[2]) * mix,
          alpha,
        )
      )
        continue
      x0 = Math.min(x0, x)
      x1 = Math.max(x1, x)
      y0 = Math.min(y0, y)
      y1 = y
    }
  }
  return x1 < 0 ? empty : { x: x0, y: y0, width: x1 - x0 + 1, height: y1 - y0 + 1 }
}

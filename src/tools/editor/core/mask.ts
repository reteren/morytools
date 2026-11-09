// Adapted from PhotoCraft (MIT OR Apache-2.0), crates/algo/src/selection.rs
// Combination, scanline wand, its colour distance and edge coverage follow the reference.
export interface Mask {
  width: number
  height: number
  data: Uint8ClampedArray
}
export interface Rect {
  x: number
  y: number
  width: number
  height: number
}
export interface Pixels {
  width: number
  height: number
  data: Uint8ClampedArray
}
export type CombineMode = 'replace' | 'add' | 'subtract' | 'intersect'
export interface WandOptions {
  tolerance: number
  contiguous: boolean
  antialias: boolean
}

export function createMask(width: number, height: number, fill = 0): Mask {
  if (
    !Number.isSafeInteger(width) ||
    !Number.isSafeInteger(height) ||
    width < 0 ||
    height < 0 ||
    !Number.isSafeInteger(width * height)
  )
    throw new RangeError('Invalid mask dimensions')
  return { width, height, data: new Uint8ClampedArray(width * height).fill(fill) }
}

export function cloneMask(m: Mask): Mask {
  return { width: m.width, height: m.height, data: m.data.slice() }
}

export function isEmpty(m: Mask): boolean {
  for (let i = 0; i < m.data.length; i++) if (m.data[i]! > 0) return false
  return true
}

export function maskBounds(m: Mask): Rect | null {
  let x0 = m.width,
    y0 = m.height,
    x1 = -1,
    y1 = -1
  for (let y = 0, i = 0; y < m.height; y++) {
    for (let x = 0; x < m.width; x++, i++) {
      if (m.data[i]! === 0) continue
      if (x < x0) x0 = x
      if (x > x1) x1 = x
      if (y < y0) y0 = y
      y1 = y
    }
  }
  return x1 < 0 ? null : { x: x0, y: y0, width: x1 - x0 + 1, height: y1 - y0 + 1 }
}

/** Returns independent storage; null is an empty selection for combination. */
export function combine(target: Mask | null, shape: Mask, mode: CombineMode): Mask {
  if (target && (target.width !== shape.width || target.height !== shape.height)) {
    throw new RangeError('Mask dimensions must match')
  }
  if (mode === 'replace' || (!target && mode === 'add')) return cloneMask(shape)
  const out = createMask(shape.width, shape.height)
  if (!target) return out
  for (let i = 0; i < out.data.length; i++) {
    const a = target.data[i]!,
      b = shape.data[i]!
    out.data[i] = mode === 'add' ? Math.max(a, b) : mode === 'subtract' ? Math.max(0, a - b) : Math.min(a, b)
  }
  return out
}

export function invertMask(m: Mask): Mask {
  const out = cloneMask(m)
  for (let i = 0; i < out.data.length; i++) out.data[i] = 255 - out.data[i]!
  return out
}

export function selectAll(w: number, h: number): Mask {
  return createMask(w, h, 255)
}

function normalizedRect(r: Rect): Rect {
  if (![r.x, r.y, r.width, r.height].every(Number.isFinite)) throw new RangeError('Invalid rectangle')
  return {
    x: Math.min(r.x, r.x + r.width),
    y: Math.min(r.y, r.y + r.height),
    width: Math.abs(r.width),
    height: Math.abs(r.height),
  }
}

export function rectMask(w: number, h: number, rect: Rect, antialias = false): Mask {
  const out = createMask(w, h),
    r = normalizedRect(rect)
  const x0 = Math.max(0, Math.floor(r.x)),
    x1 = Math.min(w, Math.ceil(r.x + r.width))
  const y0 = Math.max(0, Math.floor(r.y)),
    y1 = Math.min(h, Math.ceil(r.y + r.height))
  for (let y = y0; y < y1; y++) {
    const cy = antialias
      ? Math.max(0, Math.min(y + 1, r.y + r.height) - Math.max(y, r.y))
      : +(y + 0.5 >= r.y && y + 0.5 < r.y + r.height)
    for (let x = x0; x < x1; x++) {
      const cx = antialias
        ? Math.max(0, Math.min(x + 1, r.x + r.width) - Math.max(x, r.x))
        : +(x + 0.5 >= r.x && x + 0.5 < r.x + r.width)
      out.data[y * w + x] = cx * cy * 255
    }
  }
  return out
}

/** Accumulate exact horizontal coverage at a sampled vertical position. */
function spanCoverage(row: Float32Array, left: number, right: number, weight: number): void {
  const lo = Math.max(0, left),
    hi = Math.min(row.length, right)
  for (let x = Math.floor(lo); x < Math.ceil(hi); x++) {
    row[x] = row[x]! + Math.max(0, Math.min(x + 1, hi) - Math.max(x, lo)) * weight
  }
}

export function ellipseMask(w: number, h: number, rect: Rect, antialias = true): Mask {
  const out = createMask(w, h),
    r = normalizedRect(rect)
  if (r.width === 0 || r.height === 0) return out
  const rx = r.width / 2,
    ry = r.height / 2,
    cx = r.x + rx,
    cy = r.y + ry
  const row = new Float32Array(w),
    samples = antialias ? 8 : 1
  for (let y = Math.max(0, Math.floor(r.y)); y < Math.min(h, Math.ceil(r.y + r.height)); y++) {
    row.fill(0)
    for (let s = 0; s < samples; s++) {
      const dy = (y + (s + 0.5) / samples - cy) / ry
      if (Math.abs(dy) >= 1) continue
      const dx = rx * Math.sqrt(1 - dy * dy)
      if (antialias) spanCoverage(row, cx - dx, cx + dx, 255 / samples)
      else {
        const lo = Math.max(0, Math.min(w, Math.ceil(cx - dx - 0.5)))
        const hi = Math.max(0, Math.min(w, Math.ceil(cx + dx - 0.5)))
        out.data.fill(255, y * w + lo, y * w + hi)
      }
    }
    if (antialias) out.data.set(row, y * w)
  }
  return out
}

/** Even-odd scan conversion; four vertical samples with exact horizontal coverage. */
export function polygonMask(w: number, h: number, points: { x: number; y: number }[], antialias = true): Mask {
  const out = createMask(w, h)
  if (points.length < 3) return out
  let low = h,
    high = 0
  for (const p of points) {
    if (!Number.isFinite(p.x) || !Number.isFinite(p.y)) throw new RangeError('Invalid polygon point')
    low = Math.min(low, p.y)
    high = Math.max(high, p.y)
  }
  const row = new Float32Array(w),
    intersections = new Float64Array(points.length)
  const samples = antialias ? 4 : 1
  for (let y = Math.max(0, Math.floor(low)); y < Math.min(h, Math.ceil(high)); y++) {
    row.fill(0)
    for (let s = 0; s < samples; s++) {
      const sy = y + (s + 0.5) / samples
      let count = 0
      for (let i = 0, j = points.length - 1; i < points.length; j = i++) {
        const a = points[j]!,
          b = points[i]!
        if ((a.y <= sy && b.y > sy) || (b.y <= sy && a.y > sy)) {
          intersections[count++] = a.x + ((sy - a.y) * (b.x - a.x)) / (b.y - a.y)
        }
      }
      const xs = intersections.subarray(0, count)
      xs.sort()
      for (let i = 0; i + 1 < count; i += 2) {
        const left = xs[i]!,
          right = xs[i + 1]!
        if (antialias) spanCoverage(row, left, right, 255 / samples)
        else {
          const lo = Math.max(0, Math.min(w, Math.ceil(left - 0.5)))
          const hi = Math.max(0, Math.min(w, Math.ceil(right - 0.5)))
          out.data.fill(255, y * w + lo, y * w + hi)
        }
      }
    }
    if (antialias) out.data.set(row, y * w)
  }
  return out
}

/**
 * How far a colour is from the clicked one, as Photoshop measures it for 8-bit
 * RGB (PhotoCraft's `ColorDistance::Spread`, measured on Photoshop): the spread
 * of {0, dR, dG, dB}, so a change in the same direction on every channel counts
 * once and opposite changes add up. Partly transparent pixels were not
 * measured and use the largest channel difference.
 */
function wandDistance(d: Uint8ClampedArray, p: number, r: number, g: number, b: number, a: number): number {
  const dr = d[p]! - r,
    dg = d[p + 1]! - g,
    db = d[p + 2]! - b
  if (a === 255 && d[p + 3] === 255) return Math.max(0, dr, dg, db) - Math.min(0, dr, dg, db)
  return Math.max(Math.abs(dr), Math.abs(dg), Math.abs(db))
}

/** Levels past the tolerance over which the anti-aliased fringe fades (measured on Photoshop). */
const FRINGE_LEVELS = 216

/**
 * Magic wand, as PhotoCraft measured Photoshop's:
 * - colour distance by {@link wandDistance}, alpha within the tolerance too;
 *   fully transparent pixels match a transparent seed whatever RGB they hide
 *   (a copied selection leaves colour under zero alpha);
 * - anti-aliasing keeps the region fully selected and softens only the pixels
 *   just outside it, by how far past the tolerance their colour is;
 * - with `within` (Subtract / Intersect) a contiguous fill passes only through
 *   pixels at least half selected there, and a seed outside it finds nothing.
 */
export function magicWand(img: Pixels, x: number, y: number, options: WandOptions & { within?: Mask | null }): Mask {
  const { width: w, height: h, data: pixels } = img,
    out = createMask(w, h)
  if (pixels.length !== w * h * 4) throw new RangeError('Invalid pixel buffer')
  x = Math.floor(x)
  y = Math.floor(y)
  if (!Number.isFinite(x) || !Number.isFinite(y) || x < 0 || y < 0 || x >= w || y >= h) return out
  const seed = (y * w + x) * 4,
    r = pixels[seed]!,
    g = pixels[seed + 1]!,
    b = pixels[seed + 2]!,
    a = pixels[seed + 3]!
  const tol = Math.floor((Number.isFinite(options.tolerance) ? Math.max(0, Math.min(255, options.tolerance)) : 0) + 1e-3)
  const within = options.contiguous && options.within && options.within.data.length === w * h ? options.within.data : null
  const inside = (i: number): boolean => !within || within[i]! >= 128
  if (!inside(y * w + x)) return out
  const matches = (i: number): boolean => {
    const p = i * 4
    const pa = pixels[p + 3]!
    if (a === 0 && pa === 0) return true
    return Math.abs(pa - a) <= tol && wandDistance(pixels, p, r, g, b, a) <= tol
  }
  const marks = new Uint8Array(w * h)
  let bx0 = w,
    by0 = h,
    bx1 = -1,
    by1 = -1
  if (!options.contiguous) {
    for (let yy = 0, i = 0; yy < h; yy++) {
      for (let xx = 0; xx < w; xx++, i++) {
        if (!matches(i)) continue
        marks[i] = 1
        if (xx < bx0) bx0 = xx
        if (xx > bx1) bx1 = xx
        if (yy < by0) by0 = yy
        by1 = yy
      }
    }
  } else {
    let stack = new Uint32Array(Math.min(marks.length, 4096)),
      size = 0
    const push = (i: number): void => {
      if (size === stack.length) {
        const grown = new Uint32Array(Math.max(1, stack.length * 2))
        grown.set(stack)
        stack = grown
      }
      stack[size++] = i
    }
    const ok = (i: number): boolean => marks[i] === 0 && inside(i) && matches(i)
    push(y * w + x)
    while (size > 0) {
      const seedIndex = stack[--size]!
      if (marks[seedIndex] !== 0) continue
      const row = Math.floor(seedIndex / w) * w
      let left = seedIndex,
        right = seedIndex
      while (left > row && ok(left - 1)) left--
      while (right + 1 < row + w && ok(right + 1)) right++
      marks.fill(1, left, right + 1)
      const yy = row / w
      if (left - row < bx0) bx0 = left - row
      if (right - row > bx1) bx1 = right - row
      if (yy < by0) by0 = yy
      if (yy > by1) by1 = yy
      for (let direction = -1; direction <= 1; direction += 2) {
        const offset = direction * w
        if (left + offset < 0 || right + offset >= marks.length) continue
        let inRun = false
        for (let i = left + offset; i <= right + offset; i++) {
          const match = ok(i)
          if (match && !inRun) push(i)
          inRun = match
        }
      }
    }
  }
  if (bx1 < 0) return out
  const data = out.data
  for (let i = 0; i < marks.length; i++) if (marks[i]) data[i] = 255
  if (options.antialias) {
    // One pixel of fringe round the region, inside its box.
    const x0 = Math.max(0, bx0 - 1),
      x1 = Math.min(w - 1, bx1 + 1),
      y0 = Math.max(0, by0 - 1),
      y1 = Math.min(h - 1, by1 + 1)
    for (let yy = y0; yy <= y1; yy++) {
      for (let xx = x0; xx <= x1; xx++) {
        const i = yy * w + xx
        if (marks[i]) continue
        let touches = false
        for (let dy = -1; dy <= 1 && !touches; dy++) {
          const ny = yy + dy
          if (ny < 0 || ny >= h) continue
          for (let dx = -1; dx <= 1; dx++) {
            const nx = xx + dx
            if (nx >= 0 && nx < w && marks[ny * w + nx]) {
              touches = true
              break
            }
          }
        }
        if (!touches) continue
        const p = i * 4
        const over = Math.max(0, wandDistance(pixels, p, r, g, b, a) - tol)
        data[i] = Math.round(Math.max(0, 1 - over / FRINGE_LEVELS) * Math.min(pixels[p + 3]!, a))
      }
    }
  }
  return out
}

/** Three separable box passes approximate a Gaussian with sigma = radius, zero outside canvas. */
export function featherMask(m: Mask, radius: number): Mask {
  if (!Number.isFinite(radius) || radius <= 0 || m.data.length === 0) return cloneMask(m)
  const sigma = Math.min(radius, Math.max(m.width, m.height) * 2)
  let lower = Math.floor(Math.sqrt(4 * sigma * sigma + 1))
  if (lower % 2 === 0) lower--
  const upper = lower + 2
  const lowerCount = Math.round((12 * sigma * sigma - 3 * lower * lower - 12 * lower - 9) / (-4 * lower - 4))
  const source = new Float32Array(m.data),
    temp = new Float32Array(m.data.length)
  const sums = new Float64Array(m.width),
    { width: w, height: h } = m
  for (let pass = 0; pass < 3; pass++) {
    const r = ((pass < lowerCount ? lower : upper) - 1) / 2,
      scale = 1 / (2 * r + 1)
    if (r === 0) continue
    for (let y = 0; y < h; y++) {
      const row = y * w
      let sum = 0
      for (let x = 0; x <= Math.min(r, w - 1); x++) sum += source[row + x]!
      for (let x = 0; x < w; x++) {
        temp[row + x] = sum * scale
        if (x >= r) sum -= source[row + x - r]!
        if (x + r + 1 < w) sum += source[row + x + r + 1]!
      }
    }
    // Traverse rows, keeping a running sum per column to avoid strided full-image reads.
    sums.fill(0)
    for (let y = 0; y <= Math.min(r, h - 1); y++) {
      for (let x = 0; x < w; x++) sums[x] = sums[x]! + temp[y * w + x]!
    }
    for (let y = 0; y < h; y++) {
      const row = y * w,
        remove = (y - r) * w,
        add = (y + r + 1) * w
      for (let x = 0; x < w; x++) source[row + x] = sums[x]! * scale
      if (y >= r) for (let x = 0; x < w; x++) sums[x] = sums[x]! - temp[remove + x]!
      if (y + r + 1 < h) for (let x = 0; x < w; x++) sums[x] = sums[x]! + temp[add + x]!
    }
  }
  return { width: w, height: h, data: new Uint8ClampedArray(source) }
}

/** Square structuring element, zero outside the document; linear time independent of radius. */
function morphology(m: Mask, px: number, grow: boolean): Mask {
  const r = Math.min(Math.max(m.width, m.height), Number.isFinite(px) ? Math.max(0, Math.round(px)) : 0)
  if (r === 0 || m.data.length === 0) return cloneMask(m)
  const out = createMask(m.width, m.height),
    temp = new Uint8ClampedArray(m.data.length)
  const deque = new Int32Array(Math.max(m.width, m.height))
  const line = (src: Uint8ClampedArray, dst: Uint8ClampedArray, base: number, step: number, length: number): void => {
    let head = 0,
      tail = 0,
      added = -1
    for (let x = 0; x < length; x++) {
      const end = Math.min(length - 1, x + r)
      while (added < end) {
        const i = ++added,
          value = src[base + i * step]!
        while (
          tail > head &&
          (grow ? src[base + deque[tail - 1]! * step]! <= value : src[base + deque[tail - 1]! * step]! >= value)
        )
          tail--
        deque[tail++] = i
      }
      while (head < tail && deque[head]! < x - r) head++
      dst[base + x * step] = !grow && (x < r || x + r >= length) ? 0 : src[base + deque[head]! * step]!
    }
  }
  for (let y = 0; y < m.height; y++) line(m.data, temp, y * m.width, 1, m.width)
  for (let x = 0; x < m.width; x++) line(temp, out.data, x, m.width, m.height)
  return out
}

export function growMask(m: Mask, px: number): Mask {
  return morphology(m, px, true)
}
export function shrinkMask(m: Mask, px: number): Mask {
  return morphology(m, px, false)
}

export function maskToGray(m: Mask): Uint8ClampedArray {
  const out = new Uint8ClampedArray(m.data.length * 4)
  for (let i = 0, p = 0; i < m.data.length; i++, p += 4) {
    out[p] = out[p + 1] = out[p + 2] = m.data[i]!
    out[p + 3] = 255
  }
  return out
}

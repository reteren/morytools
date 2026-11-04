// Adapted from PhotoCraft (MIT OR Apache-2.0), crates/algo/src/selection.rs
// Combination, scanline wand and wand edge coverage follow the reference.
// Unlike PhotoCraft, wand matching always compares all four channels, including hidden RGB.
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

export function magicWand(img: Pixels, x: number, y: number, options: WandOptions): Mask {
  const { width: w, height: h, data: pixels } = img,
    out = createMask(w, h),
    marks = out.data
  if (pixels.length !== w * h * 4) throw new RangeError('Invalid pixel buffer')
  x = Math.floor(x)
  y = Math.floor(y)
  if (!Number.isFinite(x) || !Number.isFinite(y) || x < 0 || y < 0 || x >= w || y >= h) return out
  const seed = (y * w + x) * 4,
    r = pixels[seed]!,
    g = pixels[seed + 1]!,
    b = pixels[seed + 2]!,
    a = pixels[seed + 3]!
  const tolerance = Number.isFinite(options.tolerance) ? Math.max(0, Math.min(255, options.tolerance)) : 0
  const matches = (i: number): boolean => {
    const p = i * 4
    return (
      Math.abs(pixels[p]! - r) <= tolerance &&
      Math.abs(pixels[p + 1]! - g) <= tolerance &&
      Math.abs(pixels[p + 2]! - b) <= tolerance &&
      Math.abs(pixels[p + 3]! - a) <= tolerance
    )
  }
  if (!options.contiguous) {
    for (let i = 0; i < marks.length; i++) if (matches(i)) marks[i] = 255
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
    push(y * w + x)
    while (size > 0) {
      const seedIndex = stack[--size]!
      if (marks[seedIndex] !== 0) continue
      const row = Math.floor(seedIndex / w) * w
      let left = seedIndex,
        right = seedIndex
      while (left > row && marks[left - 1] === 0 && matches(left - 1)) left--
      while (right + 1 < row + w && marks[right + 1] === 0 && matches(right + 1)) right++
      marks.fill(255, left, right + 1)
      for (let direction = -1; direction <= 1; direction += 2) {
        const offset = direction * w
        if (left + offset < 0 || right + offset >= marks.length) continue
        let inRun = false
        for (let i = left + offset; i <= right + offset; i++) {
          const match = marks[i] === 0 && matches(i)
          if (match && !inRun) push(i)
          inRun = match
        }
      }
    }
  }
  if (options.antialias) softenBorder(out)
  return out
}

function softenBorder(m: Mask): void {
  const { width: w, height: h, data } = m,
    source = data.slice()
  for (let y = 0, i = 0; y < h; y++) {
    for (let x = 0; x < w; x++, i++) {
      const v = source[i]!
      let sum = 0
      for (let dy = -1; dy <= 1; dy++) {
        const yy = y + dy
        if (yy < 0 || yy >= h) {
          sum += 3 * v
          continue
        }
        const p = yy * w + x
        sum += (x > 0 ? source[p - 1]! : v) + source[p]! + (x + 1 < w ? source[p + 1]! : v)
      }
      data[i] = v * 0.5 + sum / 18
    }
  }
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

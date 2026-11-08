// Adapted from PhotoCraft (MIT OR Apache-2.0), crates/algo/src/retouch.rs
// Tone curves, luminance-preserving gamut compression and sponge saturation follow the reference.
// Local box blur, clone sampling and the carried smudge buffer are independent implementations.
import type { Mask, Pixels, Rect } from './mask'

export type ToneRange = 'shadows' | 'midtones' | 'highlights'
export type SpongeMode = 'saturate' | 'desaturate'
export interface SmudgeState {
  x: number
  y: number
  size: number
  width: number
  height: number
  /** Carried premultiplied RGBA, with all four channels in the 0..255 range. */
  data: Float32Array
}

function unit(v: number): number {
  return Number.isFinite(v) ? Math.max(0, Math.min(1, v)) : 0
}
function empty(): Rect {
  return { x: 0, y: 0, width: 0, height: 0 }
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

function dabRect(img: Pixels, x: number, y: number, size: number): Rect {
  if (![x, y, size].every(Number.isFinite) || size <= 0) return empty()
  const r = size / 2
  const left = Math.max(0, Math.min(img.width, Math.floor(x - r)))
  const top = Math.max(0, Math.min(img.height, Math.floor(y - r)))
  return {
    x: left,
    y: top,
    width: Math.max(0, Math.min(img.width, Math.ceil(x + r)) - left),
    height: Math.max(0, Math.min(img.height, Math.ceil(y + r)) - top),
  }
}

/** All callbacks work on scalar channels; there are no allocations inside pixel loops. */
function paint(
  img: Pixels,
  rect: Rect,
  x: number,
  y: number,
  size: number,
  hardness: number,
  amount: number,
  selection: Mask | null | undefined,
  pixel: (p: number, x: number, y: number, weight: number) => void,
): Rect {
  amount = unit(amount)
  if (amount === 0 || rect.width === 0 || rect.height === 0) return empty()
  const radius = size / 2,
    radius2 = radius * radius,
    inner = unit(hardness) * radius
  const inner2 = inner * inner,
    falloff = radius - inner,
    mask = selection?.data,
    data = img.data
  let minX = img.width,
    minY = img.height,
    maxX = -1,
    maxY = -1
  for (let yy = rect.y; yy < rect.y + rect.height; yy++) {
    const dy2 = (yy + 0.5 - y) ** 2
    for (let xx = rect.x; xx < rect.x + rect.width; xx++) {
      const distance2 = (xx + 0.5 - x) ** 2 + dy2
      if (distance2 >= radius2) continue
      const index = yy * img.width + xx,
        p = index * 4
      let weight = amount * (mask ? mask[index]! / 255 : 1)
      if (distance2 > inner2) {
        const t = (Math.sqrt(distance2) - inner) / falloff
        weight *= (1 - t) ** 2
      }
      if (weight === 0) continue
      const r = data[p]!,
        g = data[p + 1]!,
        b = data[p + 2]!,
        a = data[p + 3]!
      pixel(p, xx, yy, weight)
      if (data[p] === r && data[p + 1] === g && data[p + 2] === b && data[p + 3] === a) continue
      if (xx < minX) minX = xx
      if (xx > maxX) maxX = xx
      if (yy < minY) minY = yy
      maxY = yy
    }
  }
  return maxX < 0 ? empty() : { x: minX, y: minY, width: maxX - minX + 1, height: maxY - minY + 1 }
}

/** Blend a premultiplied sample with the destination, including alpha (blur and smudge). */
function mixPremult(data: Uint8ClampedArray, p: number, r: number, g: number, b: number, a: number, k: number): void {
  const oldAlpha = data[p + 3]!,
    alpha = oldAlpha * (1 - k) + a * k
  if (alpha <= 0) return
  const old = oldAlpha * (1 - k),
    incoming = 255 * k
  data[p] = (data[p]! * old + r * incoming) / alpha
  data[p + 1] = (data[p + 1]! * old + g * incoming) / alpha
  data[p + 2] = (data[p + 2]! * old + b * incoming) / alpha
  data[p + 3] = alpha
}

/** Integral image of the dab and its kernel margin, with premultiplied color channels. */
function integral(
  img: Pixels,
  rect: Rect,
  radius: number,
): { data: Float64Array; x: number; y: number; width: number; height: number } {
  const x = Math.max(0, rect.x - radius),
    y = Math.max(0, rect.y - radius)
  const width = Math.min(img.width, rect.x + rect.width + radius) - x
  const height = Math.min(img.height, rect.y + rect.height + radius) - y
  const stride = (width + 1) * 4,
    data = new Float64Array(stride * (height + 1)),
    source = img.data
  for (let yy = 0; yy < height; yy++) {
    let r = 0,
      g = 0,
      b = 0,
      a = 0
    for (let xx = 0; xx < width; xx++) {
      const p = ((y + yy) * img.width + x + xx) * 4,
        alpha = source[p + 3]! / 255
      r += source[p]! * alpha
      g += source[p + 1]! * alpha
      b += source[p + 2]! * alpha
      a += source[p + 3]!
      const out = (yy + 1) * stride + (xx + 1) * 4,
        above = out - stride
      data[out] = data[above]! + r
      data[out + 1] = data[above + 1]! + g
      data[out + 2] = data[above + 2]! + b
      data[out + 3] = data[above + 3]! + a
    }
  }
  return { data, x, y, width, height }
}

function focusDab(
  img: Pixels,
  x: number,
  y: number,
  size: number,
  hardness: number,
  strength: number,
  selection: Mask | null | undefined,
  sharpen: boolean,
): Rect {
  validate(img, selection)
  const rect = dabRect(img, x, y, size)
  if (unit(strength) === 0 || rect.width === 0 || rect.height === 0) return empty()
  const radius = sharpen ? 1 : Math.max(1, Math.min(16, Math.round(size / 25)))
  const sums = integral(img, rect, radius),
    data = sums.data,
    stride = (sums.width + 1) * 4
  return paint(img, rect, x, y, size, hardness, strength, selection, (p, xx, yy, weight) => {
    const left = Math.max(0, xx - radius - sums.x),
      top = Math.max(0, yy - radius - sums.y)
    const right = Math.min(sums.width, xx + radius + 1 - sums.x)
    const bottom = Math.min(sums.height, yy + radius + 1 - sums.y)
    const tl = top * stride + left * 4,
      tr = top * stride + right * 4
    const bl = bottom * stride + left * 4,
      br = bottom * stride + right * 4
    const scale = 1 / ((right - left) * (bottom - top))
    const r = (data[br]! - data[tr]! - data[bl]! + data[tl]!) * scale
    const g = (data[br + 1]! - data[tr + 1]! - data[bl + 1]! + data[tl + 1]!) * scale
    const b = (data[br + 2]! - data[tr + 2]! - data[bl + 2]! + data[tl + 2]!) * scale
    const a = (data[br + 3]! - data[tr + 3]! - data[bl + 3]! + data[tl + 3]!) * scale
    if (sharpen) {
      if (a <= 0 || img.data[p + 3] === 0) return
      const k = 255 / a
      img.data[p] = img.data[p]! + weight * (img.data[p]! - r * k)
      img.data[p + 1] = img.data[p + 1]! + weight * (img.data[p + 1]! - g * k)
      img.data[p + 2] = img.data[p + 2]! + weight * (img.data[p + 2]! - b * k)
    } else mixPremult(img.data, p, r, g, b, a, weight)
  })
}

/** Local box blur; the image boundary is truncated and renormalized. */
export function blurDab(
  img: Pixels,
  x: number,
  y: number,
  size: number,
  hardness: number,
  strength: number,
  selection?: Mask | null,
): Rect {
  return focusDab(img, x, y, size, hardness, strength, selection, false)
}

/** Unsharp mask with a one-pixel kernel; leaves alpha unchanged. */
export function sharpenDab(
  img: Pixels,
  x: number,
  y: number,
  size: number,
  hardness: number,
  strength: number,
  selection?: Mask | null,
): Rect {
  return focusDab(img, x, y, size, hardness, strength, selection, true)
}

/** Bilinear pixel-center sampling, transparent outside, without temporary pixel objects. */
function sample(
  data: Uint8ClampedArray | Float32Array,
  width: number,
  height: number,
  x: number,
  y: number,
  premultiplied: boolean,
  out: Float64Array,
): void {
  const ix = Math.floor(x),
    iy = Math.floor(y),
    fx = x - ix,
    fy = y - iy
  out.fill(0)
  for (let dy = 0; dy < 2; dy++) {
    const yy = iy + dy
    if (yy < 0 || yy >= height) continue
    for (let dx = 0; dx < 2; dx++) {
      const xx = ix + dx
      if (xx < 0 || xx >= width) continue
      const weight = (dx === 0 ? 1 - fx : fx) * (dy === 0 ? 1 - fy : fy)
      if (weight === 0) continue
      const p = (yy * width + xx) * 4,
        alpha = data[p + 3]!
      const k = weight * (premultiplied ? 1 : alpha / 255)
      out[0] = out[0]! + data[p]! * k
      out[1] = out[1]! + data[p + 1]! * k
      out[2] = out[2]! + data[p + 2]! * k
      out[3] = out[3]! + alpha * weight
    }
  }
}

/** Pick up a stamp at stroke start; keep this state until pointer-up. */
export function createSmudge(img: Pixels, x: number, y: number, size: number): SmudgeState {
  validate(img)
  if (![x, y, size].every(Number.isFinite) || size <= 0) throw new RangeError('Invalid smudge brush')
  const side = Math.max(1, Math.ceil(size))
  const state = { x, y, size, width: side, height: side, data: new Float32Array(side * side * 4) }
  pickup(state, img, x, y, size)
  return state
}

function pickup(state: SmudgeState, img: Pixels, x: number, y: number, size: number): void {
  // The hottest loop of the smudge brush: bilinear sampling inlined, with no
  // calls or temporary arrays per pixel (author, mory3: the finger lagged).
  const W = img.width,
    H = img.height,
    src = img.data,
    out = state.data,
    sw = state.width,
    sh = state.height
  for (let yy = 0, o = 0; yy < sh; yy++) {
    const sy = y + ((yy + 0.5) / sh - 0.5) * size - 0.5
    const iy = Math.floor(sy),
      fy = sy - iy
    for (let xx = 0; xx < sw; xx++, o += 4) {
      const sx = x + ((xx + 0.5) / sw - 0.5) * size - 0.5
      const ix = Math.floor(sx),
        fx = sx - ix
      let r = 0,
        g = 0,
        b = 0,
        a = 0
      for (let dy = 0; dy < 2; dy++) {
        const yy2 = iy + dy
        if (yy2 < 0 || yy2 >= H) continue
        const wy = dy === 0 ? 1 - fy : fy
        if (wy === 0) continue
        for (let dx = 0; dx < 2; dx++) {
          const xx2 = ix + dx
          if (xx2 < 0 || xx2 >= W) continue
          const w = (dx === 0 ? 1 - fx : fx) * wy
          if (w === 0) continue
          const p = (yy2 * W + xx2) * 4,
            al = src[p + 3]!
          const k = (w * al) / 255
          r += src[p]! * k
          g += src[p + 1]! * k
          b += src[p + 2]! * k
          a += al * w
        }
      }
      out[o] = r
      out[o + 1] = g
      out[o + 2] = b
      out[o + 3] = a
    }
  }
  state.x = x
  state.y = y
  state.size = size
}

/** Carries the previous dab, mixes it with this location, then picks up the painted result. */
export function smudgeDab(
  state: SmudgeState,
  img: Pixels,
  x: number,
  y: number,
  size: number,
  hardness: number,
  strength: number,
  selection?: Mask | null,
): Rect {
  validate(img, selection)
  const rect = dabRect(img, x, y, size)
  if (rect.width === 0 || rect.height === 0 || unit(strength) === 0) return empty()
  const sw = state.width,
    sh = state.height,
    carried = state.data
  const dirty = paint(img, rect, x, y, size, hardness, strength, selection, (p, xx, yy, weight) => {
    // Bilinear read of the carried (premultiplied) stamp, inlined.
    const u = ((xx + 0.5 - x) / size + 0.5) * sw - 0.5
    const v = ((yy + 0.5 - y) / size + 0.5) * sh - 0.5
    const iu = Math.floor(u),
      iv = Math.floor(v),
      fu = u - iu,
      fv = v - iv
    let r = 0,
      g = 0,
      b = 0,
      a = 0
    for (let dy = 0; dy < 2; dy++) {
      const yy2 = iv + dy
      if (yy2 < 0 || yy2 >= sh) continue
      const wy = dy === 0 ? 1 - fv : fv
      for (let dx = 0; dx < 2; dx++) {
        const xx2 = iu + dx
        if (xx2 < 0 || xx2 >= sw) continue
        const w = (dx === 0 ? 1 - fu : fu) * wy
        if (w === 0) continue
        const q = (yy2 * sw + xx2) * 4
        r += carried[q]! * w
        g += carried[q + 1]! * w
        b += carried[q + 2]! * w
        a += carried[q + 3]! * w
      }
    }
    mixPremult(img.data, p, r, g, b, a, weight)
  })
  pickup(state, img, x, y, size)
  return dirty
}

/** Source-over clone stamp, with a snapshot of only the sampled region (safe for aliased buffers). */
export function cloneDab(
  img: Pixels,
  source: Pixels,
  x: number,
  y: number,
  offsetX: number,
  offsetY: number,
  size: number,
  hardness: number,
  opacity: number,
  selection?: Mask | null,
): Rect {
  validate(img, selection)
  validate(source)
  if (!Number.isFinite(offsetX) || !Number.isFinite(offsetY)) return empty()
  const rect = dabRect(img, x, y, size)
  if (rect.width === 0 || rect.height === 0 || unit(opacity) === 0) return empty()
  const sx = Math.max(0, Math.min(source.width, Math.floor(rect.x + offsetX)))
  const sy = Math.max(0, Math.min(source.height, Math.floor(rect.y + offsetY)))
  const sw = Math.max(0, Math.min(source.width, Math.ceil(rect.x + rect.width + offsetX)) - sx)
  const sh = Math.max(0, Math.min(source.height, Math.ceil(rect.y + rect.height + offsetY)) - sy)
  if (sw === 0 || sh === 0) return empty()
  const copy = new Uint8ClampedArray(sw * sh * 4)
  for (let yy = 0; yy < sh; yy++) {
    const start = ((sy + yy) * source.width + sx) * 4
    copy.set(source.data.subarray(start, start + sw * 4), yy * sw * 4)
  }
  const color = new Float64Array(4)
  return paint(img, rect, x, y, size, hardness, opacity, selection, (p, xx, yy, weight) => {
    sample(copy, sw, sh, xx + offsetX - sx, yy + offsetY - sy, false, color)
    const alpha = color[3]! * weight
    if (alpha <= 0) return
    const old = img.data[p + 3]! * (1 - alpha / 255),
      out = old + alpha
    img.data[p] = (img.data[p]! * old + color[0]! * 255 * weight) / out
    img.data[p + 1] = (img.data[p + 1]! * old + color[1]! * 255 * weight) / out
    img.data[p + 2] = (img.data[p + 2]! * old + color[2]! * 255 * weight) / out
    img.data[p + 3] = out
  })
}

function toneCurve(v: number, amount: number, range: ToneRange, burn: boolean): number {
  if (range === 'midtones') {
    const bend = Math.pow(v, burn ? 1 + amount : 1 / (1 + amount))
    return v + 4 * v * (1 - v) * (bend - v)
  }
  const weight = range === 'shadows' ? (1 - v) ** 2 : v * v
  return v + amount * weight * (burn ? -v : 1 - v)
}

/** Preserve luminance while bringing saturated colors back into the RGB gamut. */
function gamut(data: Uint8ClampedArray, p: number, r: number, g: number, b: number, luminance: number): void {
  const low = Math.min(r, g, b),
    high = Math.max(r, g, b)
  let factor = 1
  if (high > 255) factor = Math.min(factor, (255 - luminance) / (high - luminance))
  if (low < 0) factor = Math.min(factor, luminance / (luminance - low))
  data[p] = luminance + (r - luminance) * factor
  data[p + 1] = luminance + (g - luminance) * factor
  data[p + 2] = luminance + (b - luminance) * factor
}

function toneDab(
  img: Pixels,
  x: number,
  y: number,
  size: number,
  hardness: number,
  exposure: number,
  range: ToneRange,
  selection: Mask | null | undefined,
  burn: boolean,
): Rect {
  validate(img, selection)
  return paint(img, dabRect(img, x, y, size), x, y, size, hardness, exposure, selection, (p, _x, _y, weight) => {
    if (img.data[p + 3] === 0) return
    const r = img.data[p]!,
      g = img.data[p + 1]!,
      b = img.data[p + 2]!
    const luminance = 0.299 * r + 0.587 * g + 0.114 * b
    const target = toneCurve(luminance / 255, weight, range, burn) * 255
    const ratio = luminance > 1e-6 ? target / luminance : 0
    gamut(img.data, p, ratio ? r * ratio : target, ratio ? g * ratio : target, ratio ? b * ratio : target, target)
  })
}

/** Luminance dodge with protected tones; preserves alpha and leaves hidden RGB untouched. */
export function dodgeDab(
  img: Pixels,
  x: number,
  y: number,
  size: number,
  hardness: number,
  exposure: number,
  range: ToneRange,
  selection?: Mask | null,
): Rect {
  return toneDab(img, x, y, size, hardness, exposure, range, selection, false)
}

export function burnDab(
  img: Pixels,
  x: number,
  y: number,
  size: number,
  hardness: number,
  exposure: number,
  range: ToneRange,
  selection?: Mask | null,
): Rect {
  return toneDab(img, x, y, size, hardness, exposure, range, selection, true)
}

/** Saturation changes around luminance, with gamut compression and unchanged alpha. */
export function spongeDab(
  img: Pixels,
  x: number,
  y: number,
  size: number,
  hardness: number,
  flow: number,
  mode: SpongeMode,
  selection?: Mask | null,
): Rect {
  validate(img, selection)
  return paint(img, dabRect(img, x, y, size), x, y, size, hardness, flow, selection, (p, _x, _y, weight) => {
    if (img.data[p + 3] === 0) return
    const r = img.data[p]!,
      g = img.data[p + 1]!,
      b = img.data[p + 2]!
    const luminance = 0.299 * r + 0.587 * g + 0.114 * b,
      k = mode === 'saturate' ? 1 + weight : 1 - weight
    gamut(
      img.data,
      p,
      luminance + (r - luminance) * k,
      luminance + (g - luminance) * k,
      luminance + (b - luminance) * k,
      luminance,
    )
  })
}

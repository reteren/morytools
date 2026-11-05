/** Adapted from Regradient (MIT, reteren): midpoint bias and luminance remapping. */

export type Rgb = [number, number, number]
export interface ColorStop { position: number; color: Rgb; midpoint?: number }
export interface OpacityStop { position: number; alpha: number; midpoint?: number }
export interface Gradient { colorStops: ColorStop[]; opacityStops: OpacityStop[] }
export type GradientStyle = 'linear' | 'radial' | 'angle' | 'reflected' | 'diamond'
export interface GradientParams {
  angle: number
  scale: number
  reverse: boolean
  /** Centre in document pixels; omitted means the document centre. */
  center?: { x: number; y: number }
}
export interface GradientValue { gradient: Gradient; style: GradientStyle; params: GradientParams }
export interface GradientMapOptions { reverse?: boolean }

const clamp01 = (v: number) => Math.max(0, Math.min(1, Number.isFinite(v) ? v : 0))
const byte = (v: number) => Math.max(0, Math.min(255, Math.round(v)))

/** The stop's midpoint places the segment's 50% color at that position. */
function bias(t: number, midpoint = 0.5): number {
  const m = Math.max(0.0001, Math.min(0.9999, midpoint))
  return Math.abs(m - 0.5) < 1e-9 ? t : Math.pow(clamp01(t), Math.log(0.5) / Math.log(m))
}

function sorted<T extends { position: number }>(stops: T[]): T[] {
  const ordered = [...stops].sort((a, b) => a.position - b.position)
  // Like Regradient's .grd parser, the last stop at a shared position wins.
  return ordered.filter((stop, i) => i === ordered.length - 1 || stop.position !== ordered[i + 1]!.position)
}

function colorAt(stops: ColorStop[], t: number): Rgb {
  if (!stops.length) return [0, 0, 0]
  if (t <= stops[0]!.position) return stops[0]!.color
  for (let i = 0; i < stops.length - 1; i++) {
    const a = stops[i]!
    const b = stops[i + 1]!
    if (t <= b.position) {
      const u = bias(b.position <= a.position ? 1 : (t - a.position) / (b.position - a.position), a.midpoint)
      return [byte(a.color[0] + (b.color[0] - a.color[0]) * u), byte(a.color[1] + (b.color[1] - a.color[1]) * u), byte(a.color[2] + (b.color[2] - a.color[2]) * u)]
    }
  }
  return stops[stops.length - 1]!.color
}

function opacityAt(stops: OpacityStop[], t: number): number {
  if (!stops.length) return 1
  if (t <= stops[0]!.position) return clamp01(stops[0]!.alpha)
  for (let i = 0; i < stops.length - 1; i++) {
    const a = stops[i]!
    const b = stops[i + 1]!
    if (t <= b.position) {
      const u = bias(b.position <= a.position ? 1 : (t - a.position) / (b.position - a.position), a.midpoint)
      return clamp01(a.alpha + (b.alpha - a.alpha) * u)
    }
  }
  return clamp01(stops[stops.length - 1]!.alpha)
}

/** Returns RGB bytes and alpha in 0..1. */
export function sampleGradient(gradient: Gradient, t: number): [number, number, number, number] {
  const c = colorAt(sorted(gradient.colorStops), clamp01(t))
  return [c[0], c[1], c[2], opacityAt(sorted(gradient.opacityStops), clamp01(t))]
}

/** Interleaved RGBA bytes, indexed by the nearest sample. */
export function gradientLut(gradient: Gradient, size: 256 | 1024 = 256): Uint8ClampedArray {
  const colors = sorted(gradient.colorStops)
  const opacity = sorted(gradient.opacityStops)
  const lut = new Uint8ClampedArray(size * 4)
  for (let i = 0; i < size; i++) {
    const t = i / (size - 1)
    const c = colorAt(colors, t)
    const n = i * 4
    lut[n] = c[0]
    lut[n + 1] = c[1]
    lut[n + 2] = c[2]
    lut[n + 3] = byte(opacityAt(opacity, t) * 255)
  }
  return lut
}

/** Fills an RGBA buffer; exposed so the math can be tested without a DOM canvas. */
export function renderGradientPixels(out: Uint8ClampedArray, gradient: Gradient, style: GradientStyle, params: GradientParams, width: number, height: number): void {
  if (out.length < width * height * 4) throw new RangeError('Gradient buffer is too small')
  const lut = gradientLut(gradient, 1024)
  const cx = params.center?.x ?? (width - 1) / 2
  const cy = params.center?.y ?? (height - 1) / 2
  const radians = (params.angle * Math.PI) / 180
  const cos = Math.cos(radians)
  const sin = Math.sin(radians)
  const factor = Math.max(10, Math.min(1000, params.scale)) / 100
  const halfW = (width - 1) / 2
  const halfH = (height - 1) / 2
  const extent = Math.max(1, (Math.abs(cos) * (width - 1) + Math.abs(sin) * (height - 1)) * factor)
  const radius = Math.max(1, Math.hypot(halfW, halfH) * factor)
  const diamond = Math.max(1, (Math.abs(cos) + Math.abs(sin)) * (halfW + halfH) * factor)
  let p = 0
  for (let y = 0; y < height; y++) {
    const dy = y - cy
    for (let x = 0; x < width; x++) {
      const dx = x - cx
      const projection = dx * cos + dy * sin
      let t: number
      switch (style) {
        case 'linear': t = 0.5 + projection / extent; break
        case 'radial': t = Math.hypot(dx, dy) / radius; break
        case 'reflected': t = Math.abs(projection) * 2 / extent; break
        case 'diamond': t = (Math.abs(projection) + Math.abs(-dx * sin + dy * cos)) / diamond; break
        case 'angle': t = (((Math.atan2(dy, dx) - radians) / (2 * Math.PI)) % 1 + 1) % 1; break
      }
      t = clamp01(params.reverse ? 1 - t : t)
      const i = Math.round(t * 1023) * 4
      out[p++] = lut[i]!
      out[p++] = lut[i + 1]!
      out[p++] = lut[i + 2]!
      out[p++] = lut[i + 3]!
    }
  }
}

/** Samples along the ramp a native gradient gets: enough to carry midpoints and opacity stops. */
const NATIVE_STOPS = 128

/**
 * The same picture as `renderGradientPixels`, drawn by the canvas itself (on
 * the GPU) for every style but diamond. Author, 2026-11-05: a plain gradient
 * dragged around ran at ~5 FPS when every frame filled pixels in JavaScript.
 * Same geometry: centre on the pixel centre, same extent, radius and angle.
 */
function nativeGradient(ctx: CanvasRenderingContext2D, gradient: Gradient, style: GradientStyle, params: GradientParams, width: number, height: number): boolean {
  const cx = (params.center?.x ?? (width - 1) / 2) + 0.5
  const cy = (params.center?.y ?? (height - 1) / 2) + 0.5
  const radians = (params.angle * Math.PI) / 180
  const cos = Math.cos(radians)
  const sin = Math.sin(radians)
  const factor = Math.max(10, Math.min(1000, params.scale)) / 100
  const extent = Math.max(1, (Math.abs(cos) * (width - 1) + Math.abs(sin) * (height - 1)) * factor)
  const radius = Math.max(1, Math.hypot((width - 1) / 2, (height - 1) / 2) * factor)
  let fill: CanvasGradient
  let tAt: (s: number) => number = (s) => s
  if (style === 'linear' || style === 'reflected') {
    const hx = (cos * extent) / 2
    const hy = (sin * extent) / 2
    fill = ctx.createLinearGradient(cx - hx, cy - hy, cx + hx, cy + hy)
    if (style === 'reflected') tAt = (s) => Math.abs(2 * s - 1)
  } else if (style === 'radial') {
    fill = ctx.createRadialGradient(cx, cy, 0, cx, cy, radius)
  } else if (typeof ctx.createConicGradient === 'function') {
    fill = ctx.createConicGradient(radians, cx, cy)
  } else {
    return false
  }
  const colors = sorted(gradient.colorStops)
  const opacity = sorted(gradient.opacityStops)
  for (let i = 0; i <= NATIVE_STOPS; i++) {
    const s = i / NATIVE_STOPS
    const t = clamp01(params.reverse ? 1 - tAt(s) : tAt(s))
    const c = colorAt(colors, t)
    fill.addColorStop(s, `rgba(${c[0]},${c[1]},${c[2]},${opacityAt(opacity, t)})`)
  }
  ctx.save()
  ctx.setTransform(1, 0, 0, 1, 0, 0)
  ctx.globalCompositeOperation = 'copy'
  ctx.globalAlpha = 1
  ctx.fillStyle = fill
  ctx.fillRect(0, 0, width, height)
  ctx.restore()
  return true
}

/** Renders a document-sized gradient into a Canvas 2D context or canvas. */
export function renderGradient(target: CanvasRenderingContext2D | HTMLCanvasElement, gradient: Gradient, style: GradientStyle, params: GradientParams, width: number, height: number): void {
  const canvas = typeof HTMLCanvasElement !== 'undefined' && target instanceof HTMLCanvasElement ? target : null
  if (canvas) {
    canvas.width = width
    canvas.height = height
  }
  const ctx = canvas ? canvas.getContext('2d') : target as CanvasRenderingContext2D
  if (!ctx) throw new Error('Canvas 2D context is unavailable')
  if (style !== 'diamond' && nativeGradient(ctx, gradient, style, params, width, height)) return
  const image = ctx.createImageData(width, height)
  renderGradientPixels(image.data, gradient, style, params, width, height)
  ctx.putImageData(image, 0, 0)
}

/** Photoshop-weighted luminance, then gradient opacity blends with source RGB. Source alpha is unchanged. */
export function applyGradientMap(src: ImageData, gradient: Gradient, opts: GradientMapOptions = {}): ImageData {
  const lut = gradientLut(gradient, 256)
  const data = src.data
  for (let i = 0; i < data.length; i += 4) {
    const r = data[i]!
    const g = data[i + 1]!
    const b = data[i + 2]!
    const luma = byte(0.299 * r + 0.587 * g + 0.114 * b)
    const j = (opts.reverse ? 255 - luma : luma) * 4
    const alpha = lut[j + 3]! / 255
    data[i] = byte(r + (lut[j]! - r) * alpha)
    data[i + 1] = byte(g + (lut[j + 1]! - g) * alpha)
    data[i + 2] = byte(b + (lut[j + 2]! - b) * alpha)
  }
  return src
}

/** Every gradient starts with an opacity stop at each end, both at 100% (author, 2026-11-05). */
const OPAQUE: OpacityStop[] = [{ position: 0, alpha: 1 }, { position: 1, alpha: 1 }]

/** Adds the two end opacity stops a gradient without any opacity stops implies. */
export function withOpacityEnds(gradient: Gradient): Gradient {
  return gradient.opacityStops.length >= 2 ? gradient : { ...gradient, opacityStops: gradient.opacityStops.length === 1 ? [{ ...gradient.opacityStops[0]!, position: 0 }, { ...gradient.opacityStops[0]!, position: 1 }] : OPAQUE.map((s) => ({ ...s })) }
}

export const GRADIENT_PRESETS: { id: 'ink' | 'transparent' | 'iron' | 'sunset'; gradient: Gradient }[] = [
  { id: 'ink', gradient: { colorStops: [{ position: 0, color: [0, 0, 0] }, { position: 1, color: [255, 255, 255] }], opacityStops: OPAQUE } },
  { id: 'transparent', gradient: { colorStops: [{ position: 0, color: [0, 0, 0] }, { position: 1, color: [0, 0, 0] }], opacityStops: [{ position: 0, alpha: 1 }, { position: 1, alpha: 0 }] } },
  { id: 'iron', gradient: { colorStops: [{ position: 0, color: [26, 28, 30] }, { position: 0.48, color: [112, 120, 124] }, { position: 1, color: [221, 224, 223] }], opacityStops: OPAQUE } },
  { id: 'sunset', gradient: { colorStops: [{ position: 0, color: [31, 24, 67] }, { position: 0.48, color: [178, 71, 89] }, { position: 1, color: [253, 200, 109] }], opacityStops: OPAQUE } },
]

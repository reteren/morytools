// Colour formats for the Color Picker. Pure math, no DOM: HEX, RGB, HSL,
// HSV, OKLCH (Björn Ottosson's OKLab, same matrices as
// crates/mory-tools/src/color_picker.rs), approximate CMYK and WCAG contrast.

export interface Rgb {
  r: number
  g: number
  b: number
}

export type ColorFormat = 'hex' | 'rgb' | 'hsl' | 'hsv' | 'oklch' | 'cmyk'
export const FORMATS: ColorFormat[] = ['hex', 'rgb', 'hsl', 'hsv', 'oklch', 'cmyk']

const round = (v: number, digits = 0) => Number(v.toFixed(digits))

export function hex({ r, g, b }: Rgb): string {
  return '#' + [r, g, b].map((v) => v.toString(16).padStart(2, '0')).join('')
}

export function parseHex(s: string): Rgb | null {
  const m = /^#?([0-9a-f]{6})$/i.exec(s.trim())
  if (!m) return null
  const n = parseInt(m[1]!, 16)
  return { r: (n >> 16) & 255, g: (n >> 8) & 255, b: n & 255 }
}

/** Hue 0–360, plus the max / min channel and their span (0–1). */
function hueOf({ r, g, b }: Rgb): { h: number; max: number; min: number; d: number } {
  const [rn, gn, bn] = [r / 255, g / 255, b / 255]
  const max = Math.max(rn, gn, bn)
  const min = Math.min(rn, gn, bn)
  const d = max - min
  let h = 0
  if (d > 0) {
    if (max === rn) h = ((gn - bn) / d) % 6
    else if (max === gn) h = (bn - rn) / d + 2
    else h = (rn - gn) / d + 4
    h *= 60
    if (h < 0) h += 360
  }
  return { h, max, min, d }
}

function toLinear(c: number): number {
  const v = c / 255
  return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4
}

export function oklch({ r, g, b }: Rgb): { l: number; c: number; h: number } {
  const [lr, lg, lb] = [toLinear(r), toLinear(g), toLinear(b)]
  const l = Math.cbrt(0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb)
  const m = Math.cbrt(0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb)
  const s = Math.cbrt(0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb)
  const L = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s
  const A = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s
  const B = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s
  let h = (Math.atan2(B, A) * 180) / Math.PI
  if (h < 0) h += 360
  return { l: L, c: Math.hypot(A, B), h }
}

export function format(color: Rgb, f: ColorFormat): string {
  const { r, g, b } = color
  switch (f) {
    case 'hex':
      return hex(color)
    case 'rgb':
      return `rgb(${r}, ${g}, ${b})`
    case 'hsl': {
      const { h, max, min, d } = hueOf(color)
      const l = (max + min) / 2
      const s = d === 0 ? 0 : d / (1 - Math.abs(2 * l - 1))
      return `hsl(${round(h)}, ${round(s * 100)}%, ${round(l * 100)}%)`
    }
    case 'hsv': {
      const { h, max, d } = hueOf(color)
      const s = max === 0 ? 0 : d / max
      return `hsv(${round(h)}, ${round(s * 100)}%, ${round(max * 100)}%)`
    }
    case 'oklch': {
      const o = oklch(color)
      // A grey has no meaningful hue.
      const hue = o.c < 0.0005 ? 0 : round(o.h, 1)
      return `oklch(${round(o.l * 100, 1)}% ${round(o.c, 3)} ${hue})`
    }
    case 'cmyk': {
      const k = 1 - Math.max(r, g, b) / 255
      const part = (v: number) => (k >= 1 ? 0 : round(((1 - v / 255 - k) / (1 - k)) * 100))
      return `cmyk(${part(r)}%, ${part(g)}%, ${part(b)}%, ${round(k * 100)}%)`
    }
  }
}

/** WCAG 2 relative luminance. */
export function luminance({ r, g, b }: Rgb): number {
  return 0.2126 * toLinear(r) + 0.7152 * toLinear(g) + 0.0722 * toLinear(b)
}

/** WCAG 2 contrast ratio, 1–21. */
export function contrast(a: Rgb, b: Rgb): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number]
  return (hi + 0.05) / (lo + 0.05)
}

/** Hue for sorting a palette: greys go last. */
export function sortHue(c: Rgb): number {
  const o = oklch(c)
  return o.c < 0.02 ? 1000 + o.l : o.h
}

// ---- reading a colour back from text (2.7.5) --------------------------------

const clamp255 = (v: number) => Math.max(0, Math.min(255, Math.round(v)))

function fromHsv(h: number, s: number, v: number): Rgb {
  const f = (n: number) => {
    const k = (n + h / 60) % 6
    return clamp255((v - v * s * Math.max(0, Math.min(k, 4 - k, 1))) * 255)
  }
  return { r: f(5), g: f(3), b: f(1) }
}

function fromHsl(h: number, s: number, l: number): Rgb {
  const a = s * Math.min(l, 1 - l)
  const f = (n: number) => {
    const k = (n + h / 30) % 12
    return clamp255((l - a * Math.max(-1, Math.min(k - 3, 9 - k, 1))) * 255)
  }
  return { r: f(0), g: f(8), b: f(4) }
}

function fromLinear(v: number): number {
  const c = v <= 0.0031308 ? 12.92 * v : 1.055 * Math.max(0, v) ** (1 / 2.4) - 0.055
  return clamp255(c * 255)
}

function fromOklch(L: number, C: number, H: number): Rgb {
  const A = C * Math.cos((H * Math.PI) / 180)
  const B = C * Math.sin((H * Math.PI) / 180)
  const l = (L + 0.3963377774 * A + 0.2158037573 * B) ** 3
  const m = (L - 0.1055613458 * A - 0.0638541728 * B) ** 3
  const s = (L - 0.0894841775 * A - 1.291485548 * B) ** 3
  return {
    r: fromLinear(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
    g: fromLinear(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
    b: fromLinear(-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s),
  }
}

/**
 * A colour typed or pasted in any of the formats `format()` writes, with or
 * without its name: `#f80`, `ff8800`, `rgb(255, 136, 0)`, `hsl(32 100% 50%)`,
 * `cmyk(0%, 47%, 100%, 0%)`… Bare numbers are read in `hint`'s format.
 */
export function parseColor(text: string, hint: ColorFormat = 'hex'): Rgb | null {
  const s = text.trim().toLowerCase()
  const short = /^#?([0-9a-f]{3})$/.exec(s)
  if (short) return parseHex([...short[1]!].map((c) => c + c).join(''))
  if (/^#[0-9a-f]{6}$/.test(s) || (hint === 'hex' && /^[0-9a-f]{6}$/.test(s))) return parseHex(s)
  const named = /^(rgb|hsl|hsv|hsb|oklch|cmyk)a?\s*\((.*)\)$/.exec(s)
  const kind = named ? (named[1] === 'hsb' ? 'hsv' : (named[1] as ColorFormat)) : hint
  const body = named ? named[2]! : s
  const nums = [...body.matchAll(/-?\d*\.?\d+(%?)/g)].map((m) => ({ v: parseFloat(m[0]), pct: m[1] === '%' }))
  if (nums.some((n) => Number.isNaN(n.v))) return null
  const unit = (n: { v: number; pct: boolean } | undefined, max: number) => (n ? (n.pct ? n.v / 100 : n.v / max) : NaN)
  const ok = (c: Rgb) => ([c.r, c.g, c.b].every(Number.isFinite) ? c : null)
  switch (kind) {
    case 'rgb':
      if (nums.length < 3) return null
      return ok({ r: clamp255(unit(nums[0], 255) * 255), g: clamp255(unit(nums[1], 255) * 255), b: clamp255(unit(nums[2], 255) * 255) })
    case 'hsl':
    case 'hsv': {
      if (nums.length < 3) return null
      const h = (((nums[0]!.v % 360) + 360) % 360)
      const a = Math.max(0, Math.min(1, unit(nums[1], 100)))
      const b = Math.max(0, Math.min(1, unit(nums[2], 100)))
      return ok(kind === 'hsl' ? fromHsl(h, a, b) : fromHsv(h, a, b))
    }
    case 'cmyk': {
      if (nums.length < 4) return null
      const [c, m, y, k] = nums.slice(0, 4).map((n) => Math.max(0, Math.min(1, unit(n, 100)))) as [number, number, number, number]
      return { r: clamp255(255 * (1 - c) * (1 - k)), g: clamp255(255 * (1 - m) * (1 - k)), b: clamp255(255 * (1 - y) * (1 - k)) }
    }
    case 'oklch': {
      if (nums.length < 3) return null
      const L = nums[0]!.pct || nums[0]!.v > 1 ? nums[0]!.v / 100 : nums[0]!.v
      return ok(fromOklch(L, nums[1]!.v, nums[2]!.v))
    }
    default:
      return null
  }
}

// ---- channels: the numbers each format is made of (2.7.8) -------------------

export interface Channel {
  /** Short name on the slider: R, G, B, H, S… */
  key: string
  min: number
  max: number
  step: number
}

const pct = (key: string): Channel => ({ key, min: 0, max: 100, step: 1 })
const hue: Channel = { key: 'H', min: 0, max: 360, step: 1 }
const byte = (key: string): Channel => ({ key, min: 0, max: 255, step: 1 })

/** The sliders under a colour field for each format. HEX is shown as H, S, B. */
export const CHANNELS: Record<ColorFormat, Channel[]> = {
  hex: [hue, pct('S'), pct('B')],
  rgb: [byte('R'), byte('G'), byte('B')],
  hsl: [hue, pct('S'), pct('L')],
  hsv: [hue, pct('S'), pct('V')],
  oklch: [pct('L'), { key: 'C', min: 0, max: 0.37, step: 0.001 }, hue],
  cmyk: [pct('C'), pct('M'), pct('Y'), pct('K')],
}

/** A colour as its format's channel values (unrounded). */
export function channelsOf(color: Rgb, f: ColorFormat): number[] {
  const { r, g, b } = color
  switch (f) {
    case 'rgb':
      return [r, g, b]
    case 'hsl': {
      const { h, max, min, d } = hueOf(color)
      const l = (max + min) / 2
      return [h, (d === 0 ? 0 : d / (1 - Math.abs(2 * l - 1))) * 100, l * 100]
    }
    case 'hex':
    case 'hsv': {
      const { h, max, d } = hueOf(color)
      return [h, (max === 0 ? 0 : d / max) * 100, max * 100]
    }
    case 'oklch': {
      const o = oklch(color)
      return [o.l * 100, o.c, o.c < 0.0005 ? 0 : o.h]
    }
    case 'cmyk': {
      const k = 1 - Math.max(r, g, b) / 255
      const part = (v: number) => (k >= 1 ? 0 : ((1 - v / 255 - k) / (1 - k)) * 100)
      return [part(r), part(g), part(b), k * 100]
    }
  }
}

/** The colour a format's channel values make. */
export function fromChannels(f: ColorFormat, v: number[]): Rgb {
  const [a = 0, b = 0, c = 0, d = 0] = v
  switch (f) {
    case 'rgb':
      return { r: clamp255(a), g: clamp255(b), b: clamp255(c) }
    case 'hsl':
      return fromHsl(a % 360, b / 100, c / 100)
    case 'hex':
    case 'hsv':
      return fromHsv(a % 360, b / 100, c / 100)
    case 'oklch':
      return fromOklch(a / 100, b, c)
    case 'cmyk':
      return { r: clamp255(255 * (1 - a / 100) * (1 - d / 100)), g: clamp255(255 * (1 - b / 100) * (1 - d / 100)), b: clamp255(255 * (1 - c / 100) * (1 - d / 100)) }
  }
}

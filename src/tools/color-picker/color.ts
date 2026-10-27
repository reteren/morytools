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

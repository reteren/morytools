// Image > Replace color (author, 2.7.9): a colour picked on the picture and
// its shades within a tolerance (matched as Delete color matches them) turn
// into another colour. Each pixel keeps how it differed from the picked
// colour: the difference is carried over in OKLab, so fifty shades of the old
// colour become fifty shades of the new one.
import type { Mask } from './mask'
import type { Rgb } from './deletecolor'

const TO_LINEAR = new Float32Array(256)
for (let i = 0; i < 256; i++) {
  const c = i / 255
  TO_LINEAR[i] = c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4)
}
/** Linear light (0..1, 4096 steps) back to an sRGB byte. */
const STEPS = 4096
const TO_SRGB = new Uint8Array(STEPS + 1)
for (let i = 0; i <= STEPS; i++) {
  const c = i / STEPS
  TO_SRGB[i] = Math.round(255 * (c <= 0.0031308 ? 12.92 * c : 1.055 * Math.pow(c, 1 / 2.4) - 0.055))
}

export function labOf(r: number, g: number, b: number, out: Float32Array, o: number): void {
  const lr = TO_LINEAR[r]!,
    lg = TO_LINEAR[g]!,
    lb = TO_LINEAR[b]!
  const l = Math.cbrt(0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb)
  const m = Math.cbrt(0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb)
  const s = Math.cbrt(0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb)
  out[o] = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s
  out[o + 1] = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s
  out[o + 2] = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s
}

const byte = (lin: number): number => TO_SRGB[Math.round((lin <= 0 ? 0 : lin >= 1 ? 1 : lin) * STEPS)]!

/** OKLab back to sRGB bytes into `d` at `p` (out-of-gamut colours clipped per channel). */
export function rgbOf(L: number, A: number, B: number, d: Uint8ClampedArray, p: number): void {
  const l = (L + 0.3963377774 * A + 0.2158037573 * B) ** 3
  const m = (L - 0.1055613458 * A - 0.0638541728 * B) ** 3
  const s = (L - 0.0894841775 * A - 1.291485548 * B) ** 3
  d[p] = byte(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s)
  d[p + 1] = byte(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s)
  d[p + 2] = byte(-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s)
}

export interface ReplaceOptions {
  from: Rgb
  to: Rgb
  /** 0..255: how many shades of `from` are taken (the largest channel difference). */
  tolerance: number
  /** 0..1: how much of each pixel's own shade survives (0: one flat colour). */
  shades: number
  selection?: Mask | null
}

/** One layer's pixels, read once; every slider move renders from them. */
export class ColorReplacer {
  private lab: Float32Array | null = null

  constructor(
    private readonly src: ImageData,
    private readonly ox: number,
    private readonly oy: number,
  ) {}

  private labs(): Float32Array {
    if (this.lab) return this.lab
    const d = this.src.data
    const n = this.src.width * this.src.height
    const lab = new Float32Array(n * 3)
    for (let i = 0; i < n; i++) if (d[i * 4 + 3]) labOf(d[i * 4]!, d[i * 4 + 1]!, d[i * 4 + 2]!, lab, i * 3)
    return (this.lab = lab)
  }

  /** The layer with the colour replaced (a new ImageData); `changed` counts touched pixels. */
  render(o: ReplaceOptions): { image: ImageData; changed: number } {
    const { width: w, height: h } = this.src
    const d = this.src.data
    const out = new ImageData(new Uint8ClampedArray(d), w, h)
    const od = out.data
    const lab = this.labs()
    const tol = Math.max(0, Math.min(255, o.tolerance))
    const soft = Math.max(1, tol * 0.25)
    const [r, g, b] = o.from
    const f = new Float32Array(3)
    const t = new Float32Array(3)
    labOf(r, g, b, f, 0)
    labOf(o.to[0], o.to[1], o.to[2], t, 0)
    const keep = Math.max(0, Math.min(1, o.shades))
    const sel = o.selection
    const tmp = new Uint8ClampedArray(3)
    let changed = 0
    for (let y = 0, p = 0, i = 0; y < h; y++) {
      const dy = y + this.oy
      for (let x = 0; x < w; x++, p += 4, i++) {
        if (d[p + 3] === 0) continue
        const diff = Math.max(Math.abs(d[p]! - r), Math.abs(d[p + 1]! - g), Math.abs(d[p + 2]! - b))
        let k = diff <= tol ? 1 : 1 - (diff - tol) / soft
        if (k <= 0) continue
        if (sel) {
          const dx = x + this.ox
          if (dx < 0 || dy < 0 || dx >= sel.width || dy >= sel.height) continue
          k *= sel.data[dy * sel.width + dx]! / 255
          if (k <= 0) continue
        }
        const q = i * 3
        rgbOf(t[0]! + (lab[q]! - f[0]!) * keep, t[1]! + (lab[q + 1]! - f[1]!) * keep, t[2]! + (lab[q + 2]! - f[2]!) * keep, tmp, 0)
        od[p] = d[p]! + (tmp[0]! - d[p]!) * k
        od[p + 1] = d[p + 1]! + (tmp[1]! - d[p + 1]!) * k
        od[p + 2] = d[p + 2]! + (tmp[2]! - d[p + 2]!) * k
        changed++
      }
    }
    return { image: out, changed }
  }
}

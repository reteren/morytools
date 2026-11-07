// Liquify brushes (2.6.8, author: a "Liquify" tool with Twirl and Fisheye,
// a size and a strength, Inverse on each). Every dab warps the pixels under a
// round brush a little; holding the brush still keeps warping, so the effect
// builds up as in Photoshop's Liquify.
import type { Mask, Pixels, Rect } from './mask'

export type LiquifyMode = 'twirl' | 'bloat'

/** Largest turn of one dab at full strength, radians (about 14°). */
const TWIRL_STEP = 0.25
/** Largest scale change of one dab at full strength. */
const BLOAT_STEP = 0.18

/**
 * One liquify dab centred at (x, y), `size` px across, `strength` 0..1.
 * Twirl turns the pixels round the centre (clockwise; `inverse` the other
 * way); bloat swells them out from it like a fisheye lens (`inverse` pulls
 * them in). The pull fades smoothly to nothing at the brush edge. Works on
 * straight RGBA, sampled bilinearly with premultiplied alpha so transparent
 * pixels do not bleed dark fringes. Returns the changed rectangle.
 */
export function liquifyDab(
  img: Pixels,
  x: number,
  y: number,
  size: number,
  strength: number,
  mode: LiquifyMode,
  inverse: boolean,
  selection?: Mask | null,
): Rect | null {
  const radius = size / 2
  if (!(radius >= 1) || !(strength > 0) || ![x, y].every(Number.isFinite)) return null
  const x0 = Math.max(0, Math.floor(x - radius))
  const y0 = Math.max(0, Math.floor(y - radius))
  const x1 = Math.min(img.width, Math.ceil(x + radius))
  const y1 = Math.min(img.height, Math.ceil(y + radius))
  const w = x1 - x0
  const h = y1 - y0
  if (w <= 0 || h <= 0) return null

  // The source: this dab's area as it was before the dab, plus a margin, as
  // pulled pixels can come from just outside the brush.
  const pad = Math.ceil(radius * BLOAT_STEP) + 2
  const sx0 = Math.max(0, x0 - pad)
  const sy0 = Math.max(0, y0 - pad)
  const sx1 = Math.min(img.width, x1 + pad)
  const sy1 = Math.min(img.height, y1 + pad)
  const sw = sx1 - sx0
  const sh = sy1 - sy0
  const src = new Float32Array(sw * sh * 4)
  const data = img.data
  for (let j = 0; j < sh; j++) {
    for (let i = 0; i < sw; i++) {
      const p = ((sy0 + j) * img.width + sx0 + i) * 4
      const q = (j * sw + i) * 4
      const a = data[p + 3]! / 255
      src[q] = data[p]! * a
      src[q + 1] = data[p + 1]! * a
      src[q + 2] = data[p + 2]! * a
      src[q + 3] = data[p + 3]!
    }
  }

  const k = Math.min(1, strength)
  const turn = (inverse ? -1 : 1) * TWIRL_STEP * k
  const swell = (inverse ? -1 : 1) * BLOAT_STEP * k
  const mask = selection?.data
  const out = [0, 0, 0, 0]
  let changed = false

  for (let py = y0; py < y1; py++) {
    for (let px = x0; px < x1; px++) {
      const dx = px + 0.5 - x
      const dy = py + 0.5 - y
      const d = Math.hypot(dx, dy) / radius
      if (d >= 1) continue
      // Smooth falloff: full pull in the middle, none at the rim.
      const f = (1 - d * d) * (1 - d * d)
      let sx: number
      let sy: number
      if (mode === 'twirl') {
        // Sample where the pixel comes from: turned back by the dab's angle.
        const a = -turn * f
        const c = Math.cos(a)
        const s = Math.sin(a)
        sx = x + dx * c - dy * s
        sy = y + dx * s + dy * c
      } else {
        // Swelling shows what lies nearer the centre, pinching what lies further.
        const m = 1 - swell * f
        sx = x + dx * m
        sy = y + dy * m
      }
      sample(src, sw, sh, sx - sx0 - 0.5, sy - sy0 - 0.5, out)
      const p = (py * img.width + px) * 4
      // Outside the selection nothing moves; at its soft edge, partly.
      const sel = mask ? mask[py * img.width + px]! / 255 : 1
      if (sel <= 0) continue
      const alpha = out[3]!
      const r = alpha > 0 ? out[0]! / (alpha / 255) : 0
      const g = alpha > 0 ? out[1]! / (alpha / 255) : 0
      const b = alpha > 0 ? out[2]! / (alpha / 255) : 0
      if (sel >= 1) {
        data[p] = r
        data[p + 1] = g
        data[p + 2] = b
        data[p + 3] = alpha
      } else {
        data[p] = data[p]! + (r - data[p]!) * sel
        data[p + 1] = data[p + 1]! + (g - data[p + 1]!) * sel
        data[p + 2] = data[p + 2]! + (b - data[p + 2]!) * sel
        data[p + 3] = data[p + 3]! + (alpha - data[p + 3]!) * sel
      }
      changed = true
    }
  }
  return changed ? { x: x0, y: y0, width: w, height: h } : null
}

/** Bilinear sample of premultiplied RGBA at (x, y), edges clamped. */
function sample(src: Float32Array, w: number, h: number, x: number, y: number, out: number[]): void {
  const cx = Math.max(0, Math.min(w - 1, x))
  const cy = Math.max(0, Math.min(h - 1, y))
  const ix = Math.min(w - 2, Math.floor(cx))
  const iy = Math.min(h - 2, Math.floor(cy))
  if (ix < 0 || iy < 0) {
    const q = (Math.round(cy) * w + Math.round(cx)) * 4
    for (let c = 0; c < 4; c++) out[c] = src[q + c]!
    return
  }
  const fx = cx - ix
  const fy = cy - iy
  const q00 = (iy * w + ix) * 4
  const q10 = q00 + 4
  const q01 = q00 + w * 4
  const q11 = q01 + 4
  for (let c = 0; c < 4; c++) {
    const top = src[q00 + c]! * (1 - fx) + src[q10 + c]! * fx
    const bottom = src[q01 + c]! * (1 - fx) + src[q11 + c]! * fx
    out[c] = top * (1 - fy) + bottom * fy
  }
}

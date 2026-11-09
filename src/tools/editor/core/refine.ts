// Adapted from PhotoCraft (MIT OR Apache-2.0), crates/algo/src/matting.rs:
// guided-filter edge refinement (He, Sun & Tang, "Guided Image Filtering"),
// smart radius, Smooth and Contrast in Photoshop's order. Quick Selection's
// Auto-Enhance uses it with PhotoCraft's settings.
//
// Only tiles the selection's edge crosses are worked on, so the cost follows
// the length of the edge, not the selected area.
import { cloneMask, type Mask, type Pixels } from './mask'

export interface RefineParams {
  /** Edge band radius in pixels (0: no image-guided refinement). */
  radius: number
  /** Adapt the band to how soft the picture's edge is. */
  smartRadius: boolean
  /** 0..100. */
  smooth: number
  /** 0..100. */
  contrast: number
}

/** Quick Selection's Auto-Enhance: flows the edge onto the picture's edges, no blockiness. */
export const AUTO_ENHANCE: RefineParams = { radius: 4, smartRadius: true, smooth: 15, contrast: 25 }
/** Anti-aliasing alone: a pixel-wide soft rim, the edge stays where it is. */
export const SOFT_EDGE: RefineParams = { radius: 0, smartRadius: false, smooth: 15, contrast: 0 }

const EPS = 1e-4
const TILE = 128

/** Mean over a (2r+1)² window clipped to the buffer. */
function boxMean(src: Float32Array, w: number, h: number, r: number): Float32Array {
  const tmp = new Float32Array(w * h)
  for (let y = 0; y < h; y++) {
    const row = y * w
    let sum = 0
    for (let x = 0; x < Math.min(r, w); x++) sum += src[row + x]!
    for (let x = 0; x < w; x++) {
      if (x + r < w) sum += src[row + x + r]!
      if (x - r - 1 >= 0) sum -= src[row + x - r - 1]!
      tmp[row + x] = sum / (Math.min(w - 1, x + r) - Math.max(0, x - r) + 1)
    }
  }
  const out = new Float32Array(w * h)
  const sums = new Float64Array(w)
  for (let y = 0; y < Math.min(r, h); y++) for (let x = 0; x < w; x++) sums[x] = sums[x]! + tmp[y * w + x]!
  for (let y = 0; y < h; y++) {
    if (y + r < h) for (let x = 0, j = (y + r) * w; x < w; x++) sums[x] = sums[x]! + tmp[j + x]!
    if (y - r - 1 >= 0) for (let x = 0, j = (y - r - 1) * w; x < w; x++) sums[x] = sums[x]! - tmp[j + x]!
    const n = Math.min(h - 1, y + r) - Math.max(0, y - r) + 1
    for (let x = 0; x < w; x++) out[y * w + x] = sums[x]! / n
  }
  return out
}

const mul = (a: Float32Array, b: Float32Array): Float32Array => {
  const o = new Float32Array(a.length)
  for (let i = 0; i < a.length; i++) o[i] = a[i]! * b[i]!
  return o
}

/** Guided filter with a colour guide (He et al., eq. 19-21). */
function guidedColor(ch: Float32Array[], p: Float32Array, w: number, h: number, r: number): Float32Array {
  const n = w * h
  const m = ch.map((c) => boxMean(c, w, h, r))
  const mp = boxMean(p, w, h, r)
  const mip = ch.map((c) => boxMean(mul(c, p), w, h, r))
  const pairs = [
    [0, 0],
    [0, 1],
    [0, 2],
    [1, 1],
    [1, 2],
    [2, 2],
  ] as const
  const mii = pairs.map(([a, b]) => boxMean(mul(ch[a]!, ch[b]!), w, h, r))
  const a0 = new Float32Array(n),
    a1 = new Float32Array(n),
    a2 = new Float32Array(n),
    bv = new Float32Array(n)
  for (let i = 0; i < n; i++) {
    const u0 = m[0]![i]!,
      u1 = m[1]![i]!,
      u2 = m[2]![i]!
    const rr = mii[0]![i]! - u0 * u0 + EPS,
      rg = mii[1]![i]! - u0 * u1,
      rb = mii[2]![i]! - u0 * u2,
      gg = mii[3]![i]! - u1 * u1 + EPS,
      gb = mii[4]![i]! - u1 * u2,
      bb = mii[5]![i]! - u2 * u2 + EPS
    const c0 = mip[0]![i]! - u0 * mp[i]!,
      c1 = mip[1]![i]! - u1 * mp[i]!,
      c2 = mip[2]![i]! - u2 * mp[i]!
    // Inverse of the symmetric 3×3 matrix.
    const i00 = gg * bb - gb * gb,
      i01 = gb * rb - rg * bb,
      i02 = rg * gb - gg * rb,
      i11 = rr * bb - rb * rb,
      i12 = rb * rg - rr * gb,
      i22 = rr * gg - rg * rg
    const det = rr * i00 + rg * i01 + rb * i02
    let x0 = 0,
      x1 = 0,
      x2 = 0
    if (Math.abs(det) >= 1e-30) {
      x0 = (i00 * c0 + i01 * c1 + i02 * c2) / det
      x1 = (i01 * c0 + i11 * c1 + i12 * c2) / det
      x2 = (i02 * c0 + i12 * c1 + i22 * c2) / det
    }
    a0[i] = x0
    a1[i] = x1
    a2[i] = x2
    bv[i] = mp[i]! - x0 * u0 - x1 * u1 - x2 * u2
  }
  const ma0 = boxMean(a0, w, h, r),
    ma1 = boxMean(a1, w, h, r),
    ma2 = boxMean(a2, w, h, r),
    mb = boxMean(bv, w, h, r)
  const q = new Float32Array(n)
  for (let i = 0; i < n; i++) q[i] = ma0[i]! * ch[0]![i]! + ma1[i]! * ch[1]![i]! + ma2[i]! * ch[2]![i]! + mb[i]!
  return q
}

/** Running max or min over a (2r+1)² window, separable. */
function extreme(src: Float32Array, w: number, h: number, r: number, max: boolean): Float32Array {
  const line = (from: Float32Array, to: Float32Array, base: number, step: number, len: number): void => {
    for (let k = 0; k < len; k++) {
      const lo = k - r < 0 ? 0 : k - r
      const hi = k + r >= len ? len - 1 : k + r
      let v = from[base + lo * step]!
      for (let j = lo + 1; j <= hi; j++) {
        const u = from[base + j * step]!
        if (max ? u > v : u < v) v = u
      }
      to[base + k * step] = v
    }
  }
  const tmp = new Float32Array(w * h)
  for (let y = 0; y < h; y++) line(src, tmp, y * w, 1, w)
  const out = new Float32Array(w * h)
  for (let x = 0; x < w; x++) line(tmp, out, x, w, h)
  return out
}

/** Transition width of the guide's luminance per pixel: local range / steepest local gradient. */
function edgeWidth(ch: Float32Array[], w: number, h: number, r: number): Float32Array {
  const n = w * h
  const lum = new Float32Array(n)
  for (let i = 0; i < n; i++) lum[i] = 0.299 * ch[0]![i]! + 0.587 * ch[1]![i]! + 0.114 * ch[2]![i]!
  const g = new Float32Array(n)
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++) {
      const gx = (lum[y * w + Math.min(w - 1, x + 1)]! - lum[y * w + Math.max(0, x - 1)]!) / 2
      const gy = (lum[Math.min(h - 1, y + 1) * w + x]! - lum[Math.max(0, y - 1) * w + x]!) / 2
      g[y * w + x] = Math.sqrt(gx * gx + gy * gy)
    }
  const gm = extreme(g, w, h, r, true),
    hi = extreme(lum, w, h, r, true),
    lo = extreme(lum, w, h, r, false)
  const out = new Float32Array(n)
  for (let i = 0; i < n; i++) out[i] = (hi[i]! - lo[i]!) / Math.max(1e-4, gm[i]!)
  return out
}

/** Distance (3-4 chamfer, in pixels) to the nearest `true` cell. */
function chamfer(seed: Uint8Array, w: number, h: number): Float32Array {
  const d = new Float32Array(w * h)
  for (let i = 0; i < d.length; i++) d[i] = seed[i] ? 0 : 1e9
  const at = (x: number, y: number): number => (x < 0 || y < 0 || x >= w || y >= h ? 1e9 : d[y * w + x]!)
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++) {
      const i = y * w + x
      d[i] = Math.min(d[i]!, at(x - 1, y) + 3, at(x, y - 1) + 3, at(x - 1, y - 1) + 4, at(x + 1, y - 1) + 4)
    }
  for (let y = h - 1; y >= 0; y--)
    for (let x = w - 1; x >= 0; x--) {
      const i = y * w + x
      d[i] = Math.min(d[i]!, at(x + 1, y) + 3, at(x, y + 1) + 3, at(x + 1, y + 1) + 4, at(x - 1, y + 1) + 4)
    }
  for (let i = 0; i < d.length; i++) d[i] = d[i]! / 3
  return d
}

function gaussian(src: Float32Array, w: number, h: number, sigma: number): Float32Array {
  const r = Math.ceil(sigma * 3)
  const k: number[] = []
  let s = 0
  for (let i = -r; i <= r; i++) {
    const v = Math.exp(-(i * i) / (2 * sigma * sigma))
    k.push(v)
    s += v
  }
  for (let i = 0; i < k.length; i++) k[i] = k[i]! / s
  const tmp = new Float32Array(w * h)
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++) {
      let a = 0
      for (let i = -r; i <= r; i++) a += src[y * w + Math.min(w - 1, Math.max(0, x + i))]! * k[i + r]!
      tmp[y * w + x] = a
    }
  const out = new Float32Array(w * h)
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++) {
      let a = 0
      for (let i = -r; i <= r; i++) a += tmp[Math.min(h - 1, Math.max(0, y + i)) * w + x]! * k[i + r]!
      out[y * w + x] = a
    }
  return out
}

/** Refines one window's coverage `m` (0..1) with the picture as guide. */
function refineWindow(ch: Float32Array[], m: Float32Array, w: number, h: number, p: RefineParams): Float32Array {
  let a: Float32Array = m.slice()
  if (p.radius > 0) {
    const boundary = new Uint8Array(w * h)
    let any = false
    for (let y = 0; y < h; y++)
      for (let x = 0; x < w; x++) {
        const i = y * w + x
        const v = m[i]! >= 0.5
        if ((x > 0 && m[i - 1]! >= 0.5 !== v) || (x + 1 < w && m[i + 1]! >= 0.5 !== v) || (y > 0 && m[i - w]! >= 0.5 !== v) || (y + 1 < h && m[i + w]! >= 0.5 !== v)) {
          boundary[i] = 1
          any = true
        }
      }
    if (any) {
      const dist = chamfer(boundary, w, h)
      const r = Math.max(1, Math.min(64, Math.ceil(p.radius)))
      const q = guidedColor(ch, m, w, h, r)
      const widths = p.smartRadius ? edgeWidth(ch, w, h, r) : null
      for (let i = 0; i < w * h; i++) {
        const reff = widths ? Math.min(Math.max(1.5, p.radius), Math.max(1.5, widths[i]!)) : p.radius
        const wgt = Math.min(1, Math.max(0, reff + 1 - dist[i]!))
        if (wgt > 0) a[i] = m[i]! + (Math.min(1, Math.max(0, q[i]!)) - m[i]!) * wgt
      }
    }
  }
  const ss = (Math.min(100, Math.max(0, p.smooth)) / 100) * 4
  if (ss >= 0.3) {
    a = gaussian(a, w, h, ss)
    const gain = 1 + ss
    for (let i = 0; i < a.length; i++) a[i] = Math.min(1, Math.max(0, (a[i]! - 0.5) * gain + 0.5))
  }
  if (p.contrast > 0) {
    const gain = 1 / (1 - (0.99 * Math.min(100, p.contrast)) / 100)
    for (let i = 0; i < a.length; i++) a[i] = Math.min(1, Math.max(0, (a[i]! - 0.5) * gain + 0.5))
  }
  return a
}

/** Pixels a refined output pixel reads around it. */
function halo(p: RefineParams): number {
  const g = Math.max(1, Math.min(64, Math.ceil(p.radius)))
  const edge = p.radius > 0 ? Math.max(Math.ceil(p.radius), 2 * g + (p.smartRadius ? g + 1 : 0)) : 0
  return edge + Math.ceil(3 * (Math.min(100, Math.max(0, p.smooth)) / 100) * 4) + 2
}

/**
 * `mask` with its edge refined against `img` (straight RGBA, document-sized).
 * Colour is weighed by opacity, so a layer's own edge counts as an edge.
 */
export function refineMask(img: Pixels, mask: Mask, p: RefineParams): Mask {
  const { width: w, height: h } = mask
  const out = cloneMask(mask)
  if (img.width !== w || img.height !== h) return out
  const src = mask.data
  const pad = halo(p)
  for (let ty = 0; ty < h; ty += TILE) {
    for (let tx = 0; tx < w; tx += TILE) {
      const cx1 = Math.min(w, tx + TILE),
        cy1 = Math.min(h, ty + TILE)
      // Only tiles the edge comes near: an edge pixel within `pad` of the tile.
      const ex0 = Math.max(0, tx - pad),
        ey0 = Math.max(0, ty - pad),
        ex1 = Math.min(w, cx1 + pad),
        ey1 = Math.min(h, cy1 + pad)
      let edge = false
      for (let y = ey0; y < ey1 && !edge; y++) {
        for (let x = ex0; x < ex1; x++) {
          const i = y * w + x
          const v = src[i]!
          if ((v > 0 && v < 255) || (x + 1 < w && (src[i + 1]! >= 128) !== (v >= 128)) || (y + 1 < h && (src[i + w]! >= 128) !== (v >= 128))) {
            edge = true
            break
          }
        }
      }
      if (!edge) continue
      const ww = ex1 - ex0,
        wh = ey1 - ey0
      const ch = [new Float32Array(ww * wh), new Float32Array(ww * wh), new Float32Array(ww * wh)]
      const m = new Float32Array(ww * wh)
      for (let y = 0; y < wh; y++)
        for (let x = 0; x < ww; x++) {
          const i = y * ww + x,
            j = (y + ey0) * w + x + ex0,
            o = j * 4
          const al = img.data[o + 3]! / 255
          ch[0]![i] = (img.data[o]! / 255) * al
          ch[1]![i] = (img.data[o + 1]! / 255) * al
          ch[2]![i] = (img.data[o + 2]! / 255) * al
          m[i] = src[j]! / 255
        }
      const a = refineWindow(ch, m, ww, wh, p)
      for (let y = ty; y < cy1; y++)
        for (let x = tx; x < cx1; x++) out.data[y * w + x] = Math.round(a[(y - ey0) * ww + x - ex0]! * 255)
    }
  }
  return out
}

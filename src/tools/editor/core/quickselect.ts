// Quick Selection: a brush that grows the selection over the colours it
// touches, out to where they end.
//
// Model (author, 2026-11-06, replacing the PhotoCraft min-cut port of 2.5.3):
// "it should react to colour: touching the white background with one pixel
// of the brush should take the whole white area". The min-cut charged every
// pixel for its distance from the stroke, so a flat area grew a few hundred
// pixels at most, and a step cost 0.25-0.5 s.
//
// Now each stroke step:
// 1. takes the pixels under the brush (the brush footprint is always selected);
// 2. learns their colours: up to six clusters in CIELAB (k-means), each with a
//    reach of its own spread plus a margin;
// 3. floods from the footprint over 4-connected pixels whose colour lies
//    within reach of a cluster and whose surroundings (a box half the brush
//    wide) look like the brush's surroundings: flat white paper and the white
//    stripe of a plaid share a colour, not surroundings. Near a border, where
//    surroundings mix both sides, colour alone takes it the last few pixels;
// 4. closes pin holes that texture and noise leave (a few pixels, scaled by
//    the brush).
// Already selected pixels are not visited again, so a step costs only the
// area it adds. Transparency counts as a colour of its own: an empty area
// and a painted one never mix.

import { createMask, type Mask, type Pixels } from './mask'

export interface QuickSelectOptions { size: number }
type Point = { x: number; y: number }

/** Reach of a colour cluster, in CIELAB ΔE: margin + spread × SPREAD, within [MIN, MAX]. */
const MARGIN = 9
const SPREAD = 2.5
const MIN_REACH = 9
const MAX_REACH = 28
/** Opacity counts like this many ΔE per full step from 0 to 1. */
const ALPHA_WEIGHT = 100
const CLUSTERS = 6
const SAMPLES = 1500

function srgbToLinear(): Float32Array {
  const t = new Float32Array(256)
  for (let i = 0; i < 256; i++) {
    const c = i / 255
    t[i] = c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4)
  }
  return t
}
const LINEAR = srgbToLinear()
const f = (t: number): number => (t > 0.008856 ? Math.cbrt(t) : 7.787 * t + 16 / 116)

/** Fixed point: CIELAB values are kept ×SCALE in 16 bits (half the memory of floats). */
const SCALE = 50

/** CIELAB (D65) plus opacity scaled to ΔE, ×SCALE, 4 values a pixel. */
function toLab(img: Pixels): Int16Array {
  const n = img.width * img.height
  const out = new Int16Array(n * 4)
  const d = img.data
  for (let i = 0; i < n; i++) {
    const r = LINEAR[d[i * 4]!]!
    const g = LINEAR[d[i * 4 + 1]!]!
    const b = LINEAR[d[i * 4 + 2]!]!
    const x = f((0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047)
    const y = f(0.2126 * r + 0.7152 * g + 0.0722 * b)
    const z = f((0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883)
    const a = d[i * 4 + 3]! / 255
    // A see-through pixel's colour matters as much as it shows.
    out[i * 4] = Math.round((116 * y - 16) * a * SCALE)
    out[i * 4 + 1] = Math.round(500 * (x - y) * a * SCALE)
    out[i * 4 + 2] = Math.round(200 * (y - z) * a * SCALE)
    out[i * 4 + 3] = Math.round(a * ALPHA_WEIGHT * SCALE)
  }
  return out
}

interface Cluster { l: number; a: number; b: number; o: number; reach: number }

/** ΔE between pixel `i` and a cluster centre (centres are kept ×SCALE too). */
function dist(lab: Int16Array, i: number, c: Cluster): number {
  const dl = lab[i * 4]! - c.l
  const da = lab[i * 4 + 1]! - c.a
  const db = lab[i * 4 + 2]! - c.b
  const dO = lab[i * 4 + 3]! - c.o
  return Math.sqrt(dl * dl + da * da + db * db + dO * dO) / SCALE
}

/**
 * The mean of every feature over a (2R+1)² box around each pixel: what a
 * pixel's surroundings look like. Flat white paper and the white stripe of a
 * plaid have the same colour but not the same surroundings.
 */
function boxMean(src: Int16Array, w: number, h: number, R: number): Int16Array {
  const tmp = new Float32Array(src.length)
  const out = new Int16Array(src.length)
  const n = 2 * R + 1
  for (let y = 0; y < h; y++) {
    for (let ch = 0; ch < 4; ch++) {
      let sum = 0
      for (let k = -R; k <= R; k++) sum += src[(y * w + Math.min(w - 1, Math.max(0, k))) * 4 + ch]!
      for (let x = 0; x < w; x++) {
        tmp[(y * w + x) * 4 + ch] = sum / n
        sum += src[(y * w + Math.min(w - 1, x + R + 1)) * 4 + ch]! - src[(y * w + Math.max(0, x - R)) * 4 + ch]!
      }
    }
  }
  for (let x = 0; x < w; x++) {
    for (let ch = 0; ch < 4; ch++) {
      let sum = 0
      for (let k = -R; k <= R; k++) sum += tmp[(Math.min(h - 1, Math.max(0, k)) * w + x) * 4 + ch]!
      for (let y = 0; y < h; y++) {
        out[(y * w + x) * 4 + ch] = Math.round(sum / n)
        sum += tmp[(Math.min(h - 1, y + R + 1) * w + x) * 4 + ch]! - tmp[(Math.max(0, y - R) * w + x) * 4 + ch]!
      }
    }
  }
  return out
}

/** k-means on a sample of the seed pixels; every cluster gets its reach. */
function learn(lab: Int16Array, seeds: Int32Array, count: number, most = CLUSTERS): Cluster[] {
  const stride = Math.max(1, Math.floor(count / SAMPLES))
  const sample: number[] = []
  for (let s = 0; s < count; s += stride) sample.push(seeds[s]!)
  const k = Math.min(most, sample.length)
  // Farthest-point start: the brush's distinct colours each get a cluster.
  const cs: Cluster[] = [{ l: lab[sample[0]! * 4]!, a: lab[sample[0]! * 4 + 1]!, b: lab[sample[0]! * 4 + 2]!, o: lab[sample[0]! * 4 + 3]!, reach: 0 }]
  while (cs.length < k) {
    let best = -1
    let far = 0
    for (const i of sample) {
      let m = Infinity
      for (const c of cs) m = Math.min(m, dist(lab, i, c))
      if (m > far) { far = m; best = i }
    }
    if (best < 0 || far < MIN_REACH / 2) break
    cs.push({ l: lab[best * 4]!, a: lab[best * 4 + 1]!, b: lab[best * 4 + 2]!, o: lab[best * 4 + 3]!, reach: 0 })
  }
  const owner = new Int32Array(sample.length)
  for (let iter = 0; iter < 6; iter++) {
    // Per cluster: sums of L, a, b, opacity and the member count.
    const sum = new Float64Array(cs.length * 5)
    sample.forEach((i, s) => {
      let bi = 0
      let bd = Infinity
      cs.forEach((c, j) => { const d = dist(lab, i, c); if (d < bd) { bd = d; bi = j } })
      owner[s] = bi
      for (let ch = 0; ch < 4; ch++) sum[bi * 5 + ch] = sum[bi * 5 + ch]! + lab[i * 4 + ch]!
      sum[bi * 5 + 4] = sum[bi * 5 + 4]! + 1
    })
    cs.forEach((c, j) => {
      const n = sum[j * 5 + 4]!
      if (n) { c.l = sum[j * 5]! / n; c.a = sum[j * 5 + 1]! / n; c.b = sum[j * 5 + 2]! / n; c.o = sum[j * 5 + 3]! / n }
    })
  }
  const sq = new Float64Array(cs.length)
  const members = new Float64Array(cs.length)
  sample.forEach((i, s) => {
    const j = owner[s]!
    const d = dist(lab, i, cs[j]!)
    sq[j] = sq[j]! + d * d
    members[j] = members[j]! + 1
  })
  cs.forEach((c, j) => {
    const n = members[j]!
    const rms = n ? Math.sqrt(sq[j]! / n) : 0
    c.reach = Math.min(MAX_REACH, Math.max(MIN_REACH, MARGIN + SPREAD * rms))
  })
  return cs.filter((_, j) => members[j]! > 0)
}

/**
 * What Quick Selection reads from a picture (colours, surroundings), worked
 * out once: the caller keeps it while the pixels stay the same, so a new
 * stroke does not start with a pause.
 */
export class QuickAnalysis {
  private labs: Int16Array | null = null
  private around: { R: number; mean: Int16Array } | null = null

  constructor(readonly image: Pixels) {
    if (!Number.isSafeInteger(image.width) || !Number.isSafeInteger(image.height) || image.width < 0 || image.height < 0 || image.data.length !== image.width * image.height * 4)
      throw new RangeError('Invalid pixel buffer')
  }

  lab(): Int16Array {
    return (this.labs ??= toLab(this.image))
  }

  surroundings(R: number): Int16Array {
    if (this.around?.R !== R) this.around = { R, mean: boxMean(this.lab(), this.image.width, this.image.height, R) }
    return this.around.mean
  }
}

export class QuickSelect {
  private readonly image: Pixels
  private readonly current: Mask
  private readonly analysis: QuickAnalysis

  constructor(source: Pixels | QuickAnalysis) {
    this.analysis = source instanceof QuickAnalysis ? source : new QuickAnalysis(source)
    this.image = this.analysis.image
    this.current = createMask(this.image.width, this.image.height)
  }

  stroke(points: Point[], options: QuickSelectOptions, add: boolean): Mask {
    const { width: w, height: h } = this.image
    const valid = points.filter((p) => Number.isFinite(p.x) && Number.isFinite(p.y))
    if (!valid.length || !w || !h) return this.mask()
    const lab = this.analysis.lab()
    const r = Math.max(0.5, (Number.isFinite(options.size) ? Math.max(1, options.size) : 1) / 2)

    // 1. The brush footprint along the stroke.
    const region = new Uint8Array(w * h)
    let seeds = new Int32Array(1024)
    let count = 0
    const push = (i: number): void => {
      if (count === seeds.length) { const s = new Int32Array(seeds.length * 2); s.set(seeds); seeds = s }
      seeds[count++] = i
    }
    let bx0 = w, by0 = h, bx1 = -1, by1 = -1
    const dab = (cx: number, cy: number): void => {
      const x0 = Math.max(0, Math.floor(cx - r)), x1 = Math.min(w - 1, Math.ceil(cx + r))
      const y0 = Math.max(0, Math.floor(cy - r)), y1 = Math.min(h - 1, Math.ceil(cy + r))
      for (let y = y0; y <= y1; y++) for (let x = x0; x <= x1; x++) {
        const dx = x + 0.5 - cx, dy = y + 0.5 - cy
        if (dx * dx + dy * dy > r * r) continue
        const i = y * w + x
        if (region[i]) continue
        region[i] = 1
        push(i)
        if (x < bx0) bx0 = x
        if (x > bx1) bx1 = x
        if (y < by0) by0 = y
        if (y > by1) by1 = y
      }
    }
    dab(valid[0]!.x, valid[0]!.y)
    for (let k = 1; k < valid.length; k++) {
      const a = valid[k - 1]!, b = valid[k]!
      const n = Math.max(1, Math.ceil(Math.hypot(b.x - a.x, b.y - a.y) / Math.max(1, r / 2)))
      for (let s = 1; s <= n; s++) dab(a.x + ((b.x - a.x) * s) / n, a.y + ((b.y - a.y) * s) / n)
    }
    if (!count) return this.mask()

    // 2. The colours the brush touched, and what surrounds them (a box
    // half the brush wide: texture finer than that averages out).
    const R = Math.max(2, Math.min(24, Math.round(r / 2)))
    const mean = this.analysis.surroundings(R)
    const clusters = learn(lab, seeds, count)
    const context = learn(mean, seeds, count, 3)
    const nearIn = (f: Int16Array, cs: Cluster[], i: number): number => {
      // Distance in units of reach: <= 1 is inside.
      let best = Infinity
      for (const c of cs) best = Math.min(best, dist(f, i, c) / c.reach)
      return best
    }
    const near = (i: number): number => nearIn(lab, clusters, i)
    const fits = (i: number): boolean => nearIn(mean, context, i) <= 1

    // 3. Flood out from the footprint. When adding, what is already selected
    // is not visited again; when taking away, only what is selected is.
    const cur = this.current.data
    const skip = (i: number): boolean => (add ? cur[i]! >= 255 : cur[i]! === 0)
    let head = 0
    /** Pixels the colour let in but the surroundings did not: where the edge snap starts. */
    const edge: number[] = []
    const visit = (j: number, x: number, y: number): void => {
      if (region[j] || skip(j) || near(j) > 1) return
      if (!fits(j)) {
        edge.push(j)
        return
      }
      region[j] = 1
      push(j)
      if (x < bx0) bx0 = x
      if (x > bx1) bx1 = x
      if (y < by0) by0 = y
      if (y > by1) by1 = y
    }
    while (head < count) {
      const i = seeds[head++]!
      const x = i % w, y = (i / w) | 0
      if (x > 0) visit(i - 1, x - 1, y)
      if (x < w - 1) visit(i + 1, x + 1, y)
      if (y > 0) visit(i - w, x, y - 1)
      if (y < h - 1) visit(i + w, x, y + 1)
    }

    // 3b. Near a border the surroundings mix both sides, so the flood stops
    // up to R short of it. Go on by colour alone, at most R further.
    let frontier = edge.filter((j) => !region[j])
    for (let d = 0; d < R && frontier.length; d++) {
      const next: number[] = []
      const take = (j: number, x: number, y: number): void => {
        if (region[j] || skip(j) || near(j) > 1) return
        region[j] = 1
        next.push(j)
        if (x < bx0) bx0 = x
        if (x > bx1) bx1 = x
        if (y < by0) by0 = y
        if (y > by1) by1 = y
      }
      for (const j of frontier) {
        if (!region[j]) {
          if (skip(j) || near(j) > 1) continue
          region[j] = 1
        }
        const x = j % w, y = (j / w) | 0
        if (x > 0) take(j - 1, x - 1, y)
        if (x < w - 1) take(j + 1, x + 1, y)
        if (y > 0) take(j - w, x, y - 1)
        if (y < h - 1) take(j + w, x, y + 1)
      }
      frontier = next
    }

    // 4. Close pin holes inside what was reached.
    const rad = Math.max(1, Math.min(4, Math.round(r / 8)))
    const box = { x0: Math.max(0, bx0 - rad), y0: Math.max(0, by0 - rad), x1: Math.min(w - 1, bx1 + rad), y1: Math.min(h - 1, by1 + rad) }
    const closed = closeHoles(region, w, box, rad)

    for (let y = box.y0; y <= box.y1; y++) for (let x = box.x0; x <= box.x1; x++) {
      const i = y * w + x
      if (!closed[(y - box.y0) * (box.x1 - box.x0 + 1) + (x - box.x0)]) continue
      cur[i] = add ? 255 : 0
    }
    return this.mask()
  }

  mask(): Mask { return { width: this.current.width, height: this.current.height, data: this.current.data.slice() } }
  reset(): void { this.current.data.fill(0) }
}

/** Morphological closing (square of radius `rad`) of `region` inside `box`; returns the box's cells. */
function closeHoles(region: Uint8Array, w: number, box: { x0: number; y0: number; x1: number; y1: number }, rad: number): Uint8Array {
  const bw = box.x1 - box.x0 + 1
  const bh = box.y1 - box.y0 + 1
  let a: Uint8Array = new Uint8Array(bw * bh)
  for (let y = 0; y < bh; y++) for (let x = 0; x < bw; x++) a[y * bw + x] = region[(y + box.y0) * w + x + box.x0]!
  const pass = (src: Uint8Array, grow: boolean, horizontal: boolean): Uint8Array => {
    const out = new Uint8Array(bw * bh)
    const len = horizontal ? bw : bh
    const lines = horizontal ? bh : bw
    for (let l = 0; l < lines; l++) {
      // Running count of set cells in the window [k - rad, k + rad].
      const at = (k: number): number => (horizontal ? l * bw + k : k * bw + l)
      let sum = 0
      for (let k = -rad; k <= rad; k++) if (k >= 0 && k < len) sum += src[at(k)]!
      for (let k = 0; k < len; k++) {
        const span = Math.min(len - 1, k + rad) - Math.max(0, k - rad) + 1
        out[at(k)] = grow ? (sum > 0 ? 1 : 0) : sum === span ? 1 : 0
        const leave = k - rad
        const enter = k + rad + 1
        if (leave >= 0) sum -= src[at(leave)]!
        if (enter < len) sum += src[at(enter)]!
      }
    }
    return out
  }
  const dilated = pass(pass(a, true, true), true, false)
  a = pass(pass(dilated, false, true), false, false)
  // Closing never takes away what the flood reached.
  for (let y = 0; y < bh; y++) for (let x = 0; x < bw; x++) if (region[(y + box.y0) * w + x + box.x0]) a[y * bw + x] = 1
  return a
}

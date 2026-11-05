// Adapted from PhotoCraft (https://github.com/storytold/photocraft, MIT OR Apache-2.0), crates/algo/src/segment/quick.rs
import { createMask, type Mask, type Pixels } from './mask'

export interface QuickSelectOptions { size: number }
type Point = { x: number; y: number }

const AREA = 0.004079, DIST = 0.002651, POW = 0.98885
const FLOOR = 0.018847, SIGMA = 0.048450, K = 1.98549
const GROW = 1.69371, GROW_FRAC = 0.103003, EPS = 1e-5
const NONE = -1

interface Window { x0: number; y0: number; x1: number; y1: number }

function distance2(x: number, y: number, a: Point, b: Point): number {
  const dx = b.x - a.x, dy = b.y - a.y, l2 = dx * dx + dy * dy
  const t = l2 ? Math.max(0, Math.min(1, ((x - a.x) * dx + (y - a.y) * dy) / l2)) : 0
  const vx = x - a.x - t * dx, vy = y - a.y - t * dy
  return vx * vx + vy * vy
}

/** FIFO push/relabel on the 8-connected colour grid used by PhotoCraft's quick selection. */
function cut(rgb: Float32Array, seed: Uint8Array, distance: Float32Array, radius: number, w: number, h: number): Uint8Array {
  const n = w * h, maxArcs = 8 * n
  const first = new Int32Array(n).fill(NONE), next = new Int32Array(maxArcs)
  const head = new Int32Array(maxArcs), cap = new Float32Array(maxArcs)
  const terminal = new Float32Array(n), source = new Float32Array(n)
  const excess = new Float64Array(n), back = new Float32Array(n)
  const height = new Int32Array(n), current = new Int32Array(n), active = new Uint8Array(n)
  let arc = 0
  const addEdge = (i: number, j: number, weight: number): void => {
    head[arc] = j; cap[arc] = weight; next[arc] = first[i]!; first[i] = arc++
    head[arc] = i; cap[arc] = weight; next[arc] = first[j]!; first[j] = arc++
    if (seed[i]) source[i] = source[i]! + weight
    if (seed[j]) source[j] = source[j]! + weight
  }
  const weight = (i: number, j: number, length: number): number => {
    const p = i * 3, q = j * 3
    const dr = rgb[p]! - rgb[q]!, dg = rgb[p + 1]! - rgb[q + 1]!, db = rgb[p + 2]! - rgb[q + 2]!
    const d = Math.sqrt(dr * dr + dg * dg + db * db)
    return (FLOOR + 1 / (1 + Math.pow(d / SIGMA, K))) / length
  }
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
    const i = y * w + x
    if (x + 1 < w) addEdge(i, i + 1, weight(i, i + 1, 1))
    if (y + 1 < h) {
      addEdge(i, i + w, weight(i, i + w, 1))
      if (x + 1 < w) addEdge(i, i + w + 1, weight(i, i + w + 1, Math.SQRT2))
      if (x > 0) addEdge(i, i + w - 1, weight(i, i + w - 1, Math.SQRT2))
    }
  }
  const grown = GROW + GROW_FRAC * radius
  for (let i = 0; i < n; i++) {
    if (seed[i] || distance[i]! <= grown) terminal[i] = source[i]! + 1
    else terminal[i] = -AREA * (1 + DIST * Math.pow(Math.max(0, distance[i]! - grown), POW))
    if (terminal[i]! > EPS) { back[i] = terminal[i]!; excess[i] = terminal[i]!; terminal[i] = 0 }
  }
  // Source-side seeds have a terminal larger than all their incident cut links.
  const queue = new Int32Array(n), bfsQueue = new Int32Array(n), sourceHeight = n + 2
  let qHead = 0, qTail = 0
  const relabel = (): void => {
    height.fill(0x3fffffff); current.set(first)
    let headIndex = 0, tailIndex = 0
    for (let i = 0; i < n; i++) if (terminal[i]! < -EPS) { height[i] = 1; bfsQueue[tailIndex++] = i }
    while (headIndex < tailIndex) {
      const i = bfsQueue[headIndex++]!
      for (let a = first[i]!; a !== NONE; a = next[a]!) {
        const j = head[a]!
        if (cap[a ^ 1]! > EPS && height[j] === 0x3fffffff) { height[j] = height[i]! + 1; bfsQueue[tailIndex++] = j }
      }
    }
    headIndex = tailIndex = 0
    for (let i = 0; i < n; i++) if (back[i]! > EPS && height[i] === 0x3fffffff) { height[i] = sourceHeight + 1; bfsQueue[tailIndex++] = i }
    while (headIndex < tailIndex) {
      const i = bfsQueue[headIndex++]!
      for (let a = first[i]!; a !== NONE; a = next[a]!) {
        const j = head[a]!
        if (cap[a ^ 1]! > EPS && height[j] === 0x3fffffff) { height[j] = height[i]! + 1; bfsQueue[tailIndex++] = j }
      }
    }
  }
  relabel()
  qHead = qTail = 0
  for (let i = 0; i < n; i++) if (excess[i]! > EPS) { active[i] = 1; queue[qTail++ % n] = i }
  let work = 0
  while (qHead < qTail) {
    const i = queue[qHead++ % n]!
    active[i] = 0
    while (excess[i]! > EPS) {
      if (height[i] === 1 && terminal[i]! < -EPS) {
        const flow = Math.min(excess[i]!, -terminal[i]!)
        terminal[i] = terminal[i]! + flow; excess[i] = excess[i]! - flow
        if (excess[i]! <= EPS) break
      }
      if (height[i] === sourceHeight + 1 && back[i]! > EPS) {
        const flow = Math.min(excess[i]!, back[i]!)
        back[i] = back[i]! - flow; terminal[i] = terminal[i]! + flow; excess[i] = excess[i]! - flow
        if (excess[i]! <= EPS) break
      }
      let a = current[i]!
      while (a !== NONE) {
        work++
        const j = head[a]!
        if (cap[a]! > EPS && height[j]! + 1 === height[i]) {
          const flow = Math.min(excess[i]!, cap[a]!)
          cap[a] = cap[a]! - flow; cap[a ^ 1] = cap[a ^ 1]! + flow; excess[i] = excess[i]! - flow; excess[j] = excess[j]! + flow
          if (!active[j] && excess[j]! > EPS) { active[j] = 1; queue[qTail++ % n] = j }
          if (excess[i]! <= EPS) break
        }
        a = next[a]!; current[i] = a
      }
      if (excess[i]! <= EPS) break
      let minHeight = terminal[i]! < -EPS ? 0 : 0x3fffffff
      if (back[i]! > EPS) minHeight = Math.min(minHeight, sourceHeight)
      for (a = first[i]!; a !== NONE; a = next[a]!) if (cap[a]! > EPS) minHeight = Math.min(minHeight, height[head[a]!]!)
      if (minHeight === 0x3fffffff) break
      height[i] = minHeight + 1; current[i] = first[i]!
    }
    if (work > arc * 2 + n) { relabel(); work = 0 }
  }
  // Residual source reachability gives the smallest minimum cut.
  const selected = new Uint8Array(n)
  qHead = qTail = 0
  for (let i = 0; i < n; i++) if (terminal[i]! > EPS) { selected[i] = 1; queue[qTail++ % n] = i }
  while (qHead < qTail) {
    const i = queue[qHead++ % n]!
    for (let a = first[i]!; a !== NONE; a = next[a]!) {
      const j = head[a]!
      if (cap[a]! > EPS && !selected[j]) { selected[j] = 1; queue[qTail++ % n] = j }
    }
  }
  for (let i = 0; i < n; i++) if (seed[i] || distance[i]! <= grown) selected[i] = 1
  return selected
}

export class QuickSelect {
  private readonly image: Pixels
  private readonly current: Mask

  constructor(img: Pixels) {
    if (!Number.isSafeInteger(img.width) || !Number.isSafeInteger(img.height) || img.width < 0 || img.height < 0 || img.data.length !== img.width * img.height * 4)
      throw new RangeError('Invalid pixel buffer')
    this.image = img
    this.current = createMask(img.width, img.height)
  }

  private sample(window: Window, step: number): { rgb: Float32Array; w: number; h: number } {
    const { width, data } = this.image
    const w = Math.ceil((window.x1 - window.x0) / step), h = Math.ceil((window.y1 - window.y0) / step)
    const rgb = new Float32Array(w * h * 3)
    for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
      let r = 0, g = 0, b = 0, samples = 0
      for (let oy = 0; oy < step; oy++) for (let ox = 0; ox < step; ox++) {
        const sx = window.x0 + x * step + ox, sy = window.y0 + y * step + oy
        if (sx >= window.x1 || sy >= window.y1) continue
        const p = (sy * width + sx) * 4, alpha = data[p + 3]! / 255
        r += (data[p]! / 255) * alpha + 0.5 * (1 - alpha)
        g += (data[p + 1]! / 255) * alpha + 0.5 * (1 - alpha)
        b += (data[p + 2]! / 255) * alpha + 0.5 * (1 - alpha)
        samples++
      }
      const i = (y * w + x) * 3
      rgb[i] = r / samples; rgb[i + 1] = g / samples; rgb[i + 2] = b / samples
    }
    return { rgb, w, h }
  }

  stroke(points: Point[], options: QuickSelectOptions, add: boolean): Mask {
    const { width, height } = this.image
    if (!points.length || !width || !height) return this.mask()
    const valid = points.filter(p => Number.isFinite(p.x) && Number.isFinite(p.y))
    if (!valid.length) return this.mask()
    const size = Number.isFinite(options.size) ? Math.max(1, options.size) : 1
    const radius = size / 2, step = width * height <= 512 * 512 ? 1 : 2
    let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity
    for (const p of valid) { x0 = Math.min(x0, p.x - radius); y0 = Math.min(y0, p.y - radius); x1 = Math.max(x1, p.x + radius); y1 = Math.max(y1, p.y + radius) }
    if (x1 < 0 || y1 < 0 || x0 >= width || y0 >= height) return this.mask()
    let margin = Math.max(48, size), selected: Uint8Array = new Uint8Array(0), window: Window = { x0: 0, y0: 0, x1: 0, y1: 0 }, lw = 0, lh = 0
    // Grow the PhotoCraft working window until the cut no longer reaches an inner side.
    for (;;) {
      window = {
        x0: Math.max(0, Math.floor((x0 - margin) / step) * step), y0: Math.max(0, Math.floor((y0 - margin) / step) * step),
        x1: Math.min(width, Math.ceil(x1 + margin)), y1: Math.min(height, Math.ceil(y1 + margin)),
      }
      const sampled = this.sample(window, step)
      lw = sampled.w; lh = sampled.h
      const seeds = new Uint8Array(lw * lh), distances = new Float32Array(lw * lh)
      const local = valid.map(p => ({ x: (p.x - window.x0) / step, y: (p.y - window.y0) / step }))
      for (let y = 0; y < lh; y++) for (let x = 0; x < lw; x++) {
        let best = Infinity
        if (local.length === 1) best = distance2(x + 0.5, y + 0.5, local[0]!, local[0]!)
        else for (let k = 1; k < local.length; k++) best = Math.min(best, distance2(x + 0.5, y + 0.5, local[k - 1]!, local[k]!))
        const i = y * lw + x
        distances[i] = Math.sqrt(best) - radius / step
        if (distances[i]! <= 0) seeds[i] = 1
      }
      if (!seeds.some(Boolean)) break
      selected = cut(sampled.rgb, seeds, distances, radius / step, lw, lh)
      let touches = false
      if (window.x0 > 0 || window.x1 < width) for (let y = 0; y < lh; y++) if ((window.x0 > 0 && selected[y * lw]) || (window.x1 < width && selected[y * lw + lw - 1])) { touches = true; break }
      if (!touches && (window.y0 > 0 || window.y1 < height)) for (let x = 0; x < lw; x++) if ((window.y0 > 0 && selected[x]) || (window.y1 < height && selected[(lh - 1) * lw + x])) { touches = true; break }
      if (!touches || (window.x0 === 0 && window.y0 === 0 && window.x1 === width && window.y1 === height)) break
      margin *= 2
    }
    // Bilinear reconstruction at pixel centres matches PhotoCraft's half-size mask edges.
    const at = (x: number, y: number): number => selected[Math.max(0, Math.min(lh - 1, y)) * lw + Math.max(0, Math.min(lw - 1, x))] ?? 0
    for (let y = window.y0; y < window.y1; y++) {
      const fy = (y - window.y0 + 0.5) / step - 0.5, iy = Math.floor(fy), ty = fy - iy
      for (let x = window.x0; x < window.x1; x++) {
        const fx = (x - window.x0 + 0.5) / step - 0.5, ix = Math.floor(fx), tx = fx - ix
        const value = ((at(ix, iy) * (1 - tx) + at(ix + 1, iy) * tx) * (1 - ty) + (at(ix, iy + 1) * (1 - tx) + at(ix + 1, iy + 1) * tx) * ty) * 255
        const i = y * width + x
        this.current.data[i] = add ? Math.max(this.current.data[i]!, value) : Math.max(0, this.current.data[i]! - value)
      }
    }
    return this.mask()
  }

  mask(): Mask { return { width: this.current.width, height: this.current.height, data: this.current.data.slice() } }
  reset(): void { this.current.data.fill(0) }
}

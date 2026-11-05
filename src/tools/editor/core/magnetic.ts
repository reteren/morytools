// Adapted from PhotoCraft (https://github.com/storytold/photocraft, MIT OR Apache-2.0), crates/algo/src/magnetic.rs
import type { Pixels } from './mask'

export interface MagneticOptions {
  width: number
  contrast: number
  frequency: number
}

type Point = { x: number; y: number }
type Anchor = { point: Point; count: number }

const DX = [1, 1, 0, -1, -1, -1, 0, 1]
const DY = [0, 1, 1, 1, 0, -1, -1, -1]
const SQRT2 = Math.SQRT2

function distance(a: Point, b: Point): number {
  return Math.hypot(a.x - b.x, a.y - b.y)
}

function segmentDistance2(x: number, y: number, a: Point, b: Point): number {
  const vx = b.x - a.x,
    vy = b.y - a.y,
    length2 = vx * vx + vy * vy
  const t = length2 ? Math.max(0, Math.min(1, ((x - a.x) * vx + (y - a.y) * vy) / length2)) : 0
  const dx = x - a.x - t * vx,
    dy = y - a.y - t * vy
  return dx * dx + dy * dy
}

function simplify(points: Point[], tolerance = 0.5): Point[] {
  if (points.length < 3) return points.slice()
  const keep = new Uint8Array(points.length), stack: number[] = [0, points.length - 1]
  keep[0] = keep[points.length - 1] = 1
  while (stack.length) {
    const end = stack.pop()!, start = stack.pop()!
    let best = tolerance * tolerance, at = -1
    for (let i = start + 1; i < end; i++) {
      const d = segmentDistance2(points[i]!.x, points[i]!.y, points[start]!, points[end]!)
      if (d > best) { best = d; at = i }
    }
    if (at >= 0) { keep[at] = 1; stack.push(start, at, at, end) }
  }
  return points.filter((_, i) => keep[i] !== 0)
}

/** A live wire search guided by pointer positions, with fixed and automatic fastening points. */
export class MagneticLasso {
  private readonly w: number
  private readonly h: number
  private readonly options: MagneticOptions
  private readonly strength: Uint8Array
  private readonly gx: Int8Array
  private readonly gy: Int8Array
  private fixed: Point[] = []
  private anchors: Anchor[] = []
  private guide: Point[] = []
  private live: Point[] = []

  constructor(img: Pixels, options: MagneticOptions) {
    const { width: w, height: h, data } = img
    if (!Number.isSafeInteger(w) || !Number.isSafeInteger(h) || w < 0 || h < 0 || data.length !== w * h * 4)
      throw new RangeError('Invalid pixel buffer')
    this.w = w
    this.h = h
    this.options = {
      width: Number.isFinite(options.width) ? Math.max(1, Math.min(256, options.width)) : 10,
      contrast: Number.isFinite(options.contrast) ? Math.max(0.01, Math.min(1, options.contrast)) : 0.1,
      frequency: Number.isFinite(options.frequency) ? Math.max(0, Math.min(100, options.frequency)) : 57,
    }
    const n = w * h, gray = new Uint8Array(n)
    this.strength = new Uint8Array(n)
    this.gx = new Int8Array(n)
    this.gy = new Int8Array(n)
    // Premultiplication gives transparent shapes an edge but ignores hidden RGB.
    for (let i = 0, p = 0; i < n; i++, p += 4) {
      gray[i] = ((data[p]! * 77 + data[p + 1]! * 150 + data[p + 2]! * 29) * data[p + 3]!) >>> 16
    }
    for (let y = 0; y < h; y++) {
      const row = y * w, up = Math.max(0, y - 1) * w, down = Math.min(h - 1, y + 1) * w
      for (let x = 0; x < w; x++) {
        const i = row + x, left = row + Math.max(0, x - 1), right = row + Math.min(w - 1, x + 1)
        const vx = gray[right]! - gray[left]!, vy = gray[down + x]! - gray[up + x]!
        const ax = data[right * 4 + 3]! - data[left * 4 + 3]!, ay = data[(down + x) * 4 + 3]! - data[(up + x) * 4 + 3]!
        const useAlpha = ax * ax + ay * ay > vx * vx + vy * vy
        const dx = useAlpha ? ax : vx, dy = useAlpha ? ay : vy
        const major = Math.max(Math.abs(dx), Math.abs(dy)), minor = Math.min(Math.abs(dx), Math.abs(dy))
        this.strength[i] = Math.min(255, major + (minor >> 1))
        this.gx[i] = dx >> 1
        this.gy[i] = dy >> 1
      }
    }
  }

  private clamp(x: number, y: number): Point | null {
    if (!this.w || !this.h || !Number.isFinite(x) || !Number.isFinite(y)) return null
    return { x: Math.max(0, Math.min(this.w - 1, x)), y: Math.max(0, Math.min(this.h - 1, y)) }
  }

  private ridge(i: number, x: number, y: number): boolean {
    const dx = this.gx[i]!, dy = this.gy[i]!
    if (!dx && !dy) return false
    const sx = Math.abs(dx) >= 0.4142 * Math.abs(dy) ? Math.sign(dx) : 0
    const sy = Math.abs(dy) >= 0.4142 * Math.abs(dx) ? Math.sign(dy) : 0
    const x0 = Math.max(0, Math.min(this.w - 1, x - sx)), x1 = Math.max(0, Math.min(this.w - 1, x + sx))
    const y0 = Math.max(0, Math.min(this.h - 1, y - sy)), y1 = Math.max(0, Math.min(this.h - 1, y + sy))
    return this.strength[i]! >= this.strength[y0 * this.w + x0]! && this.strength[i]! >= this.strength[y1 * this.w + x1]!
  }

  private snap(p: Point): Point {
    const radius = this.options.width, threshold = this.options.contrast * 255
    const x0 = Math.max(0, Math.floor(p.x - radius)), x1 = Math.min(this.w - 1, Math.ceil(p.x + radius))
    const y0 = Math.max(0, Math.floor(p.y - radius)), y1 = Math.min(this.h - 1, Math.ceil(p.y + radius))
    let best = 0, result = p
    for (let y = y0; y <= y1; y++) for (let x = x0; x <= x1; x++) {
      const d = Math.hypot(x + 0.5 - p.x, y + 0.5 - p.y), i = y * this.w + x
      if (d > radius || this.strength[i]! < threshold || !this.ridge(i, x, y)) continue
      const score = this.strength[i]! * (1 - 0.25 * d / radius)
      if (score > best) { best = score; result = { x: x + 0.5, y: y + 0.5 } }
    }
    return result
  }

  private trace(a: Point, b: Point, guide: Point[]): Point[] {
    if (distance(a, b) < 0.5) return [a, b]
    const path = [a, ...guide, b]
    const output: Point[] = [a]
    let start = a, section: Point[] = [a], length = 0
    for (let k = 1; k < path.length; k++) {
      const next = path[k]!
      let from = path[k - 1]!, remaining = distance(from, next)
      while (length + remaining > 192 && remaining > 0) {
        const t = (192 - length) / remaining
        const middle = { x: from.x + (next.x - from.x) * t, y: from.y + (next.y - from.y) * t }
        section.push(middle)
        output.push(...this.tracePiece(start, middle, section).slice(1))
        start = middle; section = [middle]; from = middle; remaining = distance(from, next); length = 0
      }
      section.push(next); length += remaining
    }
    output.push(...this.tracePiece(start, b, section).slice(1))
    return simplify(output)
  }

  private tracePiece(a: Point, b: Point, guide: Point[]): Point[] {
    const radius = this.options.width + 1.5, r2 = radius * radius
    let minX = Math.min(a.x, b.x), minY = Math.min(a.y, b.y), maxX = Math.max(a.x, b.x), maxY = Math.max(a.y, b.y)
    for (const p of guide) { minX = Math.min(minX, p.x); minY = Math.min(minY, p.y); maxX = Math.max(maxX, p.x); maxY = Math.max(maxY, p.y) }
    const x0 = Math.max(0, Math.floor(minX - radius - 1)), y0 = Math.max(0, Math.floor(minY - radius - 1))
    const x1 = Math.min(this.w, Math.ceil(maxX + radius + 2)), y1 = Math.min(this.h, Math.ceil(maxY + radius + 2))
    const w = x1 - x0, h = y1 - y0, n = w * h
    if (!n) return [a, b]
    const near = new Float32Array(n).fill(Infinity), cost = new Float32Array(n).fill(Infinity)
    const threshold = this.options.contrast * 255
    for (let k = 1; k < guide.length; k++) {
      const p = guide[k - 1]!, q = guide[k]!
      const sx = Math.max(x0, Math.floor(Math.min(p.x, q.x) - radius)), ex = Math.min(x1, Math.ceil(Math.max(p.x, q.x) + radius + 1))
      const sy = Math.max(y0, Math.floor(Math.min(p.y, q.y) - radius)), ey = Math.min(y1, Math.ceil(Math.max(p.y, q.y) + radius + 1))
      for (let y = sy; y < ey; y++) for (let x = sx; x < ex; x++) {
        const d = segmentDistance2(x + 0.5, y + 0.5, p, q), i = (y - y0) * w + x - x0
        if (d < near[i]!) near[i] = d
      }
    }
    const start = (Math.floor(a.y) - y0) * w + Math.floor(a.x) - x0
    const goal = (Math.floor(b.y) - y0) * w + Math.floor(b.x) - x0
    near[start] = near[goal] = 0
    for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
      const i = y * w + x, d2 = near[i]!
      if (d2 > r2) continue
      const gi = (y + y0) * this.w + x + x0, strength = this.strength[gi]!
      const edge = strength >= threshold && this.ridge(gi, x + x0, y + y0)
      const good = Math.max(0, Math.min(1, (strength - threshold) / Math.max(threshold, 5))) * (0.6 + 0.4 * strength / 255)
      cost[i] = 0.43 * (edge ? 0 : 1) + 0.43 * (1 - good) + 0.02 + 0.4 * Math.min(1, Math.sqrt(d2 / r2))
    }
    const dist = new Float64Array(n).fill(Infinity), prev = new Int32Array(n).fill(-1)
    const heapI: number[] = [start], heapD: number[] = [0]
    dist[start] = 0
    const push = (i: number, d: number): void => { let p = heapI.length; heapI.push(i); heapD.push(d); while (p > 0) { const parent = (p - 1) >> 1; if (heapD[parent]! <= d) break; heapI[p] = heapI[parent]!; heapD[p] = heapD[parent]!; p = parent } heapI[p] = i; heapD[p] = d }
    while (heapI.length) {
      const i = heapI[0]!, d = heapD[0]!, endI = heapI.pop()!, endD = heapD.pop()!
      if (heapI.length) { let p = 0; while (true) { let c = p * 2 + 1; if (c >= heapI.length) break; if (c + 1 < heapI.length && heapD[c + 1]! < heapD[c]!) c++; if (heapD[c]! >= endD) break; heapI[p] = heapI[c]!; heapD[p] = heapD[c]!; p = c } heapI[p] = endI; heapD[p] = endD }
      if (d > dist[i]!) continue
      if (i === goal) break
      const x = i % w, y = (i / w) | 0, gi = (y + y0) * this.w + x + x0
      for (let k = 0; k < 8; k++) {
        const nx = x + DX[k]!, ny = y + DY[k]!
        if (nx < 0 || nx >= w || ny < 0 || ny >= h) continue
        const j = ny * w + nx, node = cost[j]!
        if (!Number.isFinite(node)) continue
        const gj = (ny + y0) * this.w + nx + x0, len = DX[k]! && DY[k]! ? SQRT2 : 1
        let direction = 2 / 3
        if (this.strength[gi]! >= threshold / 2 && this.strength[gj]! >= threshold / 2) {
          const pm = Math.hypot(this.gx[gi]!, this.gy[gi]!) || 1, qm = Math.hypot(this.gx[gj]!, this.gy[gj]!) || 1
          const px = this.gy[gi]! / pm, py = -this.gx[gi]! / pm
          const qx = this.gy[gj]! / qm, qy = -this.gx[gj]! / qm
          const pd = Math.min(1, Math.abs((px * DX[k]! + py * DY[k]!) / len))
          const qd = Math.min(1, Math.abs((qx * DX[k]! + qy * DY[k]!) / len))
          direction = (2 / (3 * Math.PI)) * (Math.acos(pd) + Math.acos(qd))
        }
        const nd = d + node * len + 0.14 * direction
        if (nd < dist[j]!) { dist[j] = nd; prev[j] = i; push(j, nd) }
      }
    }
    if (!Number.isFinite(dist[goal]!)) return [a, b]
    const result: Point[] = []
    for (let i = goal, steps = 0; i >= 0 && steps < n; i = prev[i]!, steps++) {
      result.push({ x: x0 + i % w + 0.5, y: y0 + ((i / w) | 0) + 0.5 })
      if (i === start) break
    }
    result.reverse(); result[0] = a; result[result.length - 1] = b
    return result
  }

  start(x: number, y: number): void {
    const p = this.clamp(x, y)
    this.fixed = p ? [this.snap(p)] : []
    this.anchors = this.fixed.length ? [{ point: this.fixed[0]!, count: 1 }] : []
    this.guide = []; this.live = []
  }

  move(x: number, y: number): Point[] {
    const p = this.clamp(x, y)
    if (!p || !this.anchors.length) return this.points()
    const target = this.snap(p), from = this.anchors[this.anchors.length - 1]!.point
    if (!this.guide.length || distance(this.guide[this.guide.length - 1]!, p) > 1) this.guide.push(p)
    this.live = this.trace(from, target, this.guide)
    // Photoshop's Frequency controls how often a settled live wire becomes an anchor.
    const limit = 32 + (100 - this.options.frequency) * 2
    let length = 0, cut = -1
    for (let i = 1; i < this.live.length; i++) {
      length += distance(this.live[i - 1]!, this.live[i]!)
      if (length >= limit && cut < 0) cut = i
    }
    if (cut > 0 && length >= limit + 12) {
      const prefix = this.live.slice(1, cut + 1), anchor = prefix[prefix.length - 1]!
      this.fixed.push(...prefix)
      this.anchors.push({ point: anchor, count: this.fixed.length })
      this.guide = [p]
      this.live = this.trace(anchor, target, [p])
    }
    return [...this.fixed, ...this.live.slice(1)]
  }

  anchor(x: number, y: number): void {
    const p = this.clamp(x, y)
    if (!p) return
    if (!this.anchors.length) { this.start(x, y); return }
    const target = this.snap(p), from = this.anchors[this.anchors.length - 1]!.point
    const segment = this.trace(from, target, [...this.guide, p])
    this.fixed.push(...segment.slice(1))
    this.anchors.push({ point: target, count: this.fixed.length })
    this.guide = []; this.live = []
  }

  undoAnchor(): void {
    if (this.anchors.length <= 1) return
    this.anchors.pop()
    this.fixed.length = this.anchors[this.anchors.length - 1]!.count
    this.guide = []; this.live = []
  }

  points(): Point[] { return this.fixed.slice() }

  close(): Point[] {
    if (!this.anchors.length) return []
    const outline = this.live.length > 1 ? [...this.fixed, ...this.live.slice(1)] : this.fixed.slice()
    if (outline.length < 2) return outline
    const first = this.anchors[0]!.point, last = outline[outline.length - 1]!
    return simplify([...outline, ...this.trace(last, first, [last, first]).slice(1)])
  }
}

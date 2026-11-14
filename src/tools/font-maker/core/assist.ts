/**
 * Turning pointer movement into a brush stroke, with or without hand assist
 * (docs/tools/font-maker.md):
 *
 * - stabiliser ("lazy brush"): the stroke follows the pointer on a string, so
 *   the tremor of the hand never reaches it;
 * - width from speed, as on signature pads: faster is thinner; a pen's pressure wins;
 * - smoothing of the finished line and tapered ends;
 * - a nearly straight line becomes straight.
 *
 * Points are `[x, y, radius]` in font units; speeds and distances that depend
 * on the hand are measured in screen pixels (`pxPerUnit`).
 */

export type StrokePoint = [number, number, number]

export interface AssistOptions {
  /** Hand assist on. Off: the stroke is what the pointer did, at one width. */
  on: boolean
  /** 0..1: how hard the stabiliser pulls and how much the line is smoothed. */
  strength: number
  /** Brush radius, font units. */
  radius: number
  /** Screen pixels per font unit at the current zoom. */
  pxPerUnit: number
  /** Eraser: one width, no taper, no straightening. */
  erase?: boolean
}

const dist = (a: { x: number; y: number }, b: { x: number; y: number }) => Math.hypot(a.x - b.x, a.y - b.y)

export class StrokeBuilder {
  private readonly o: AssistOptions
  private brush: { x: number; y: number; t: number }
  private pointer: { x: number; y: number }
  private width = 1
  private readonly out: StrokePoint[] = []

  constructor(o: AssistOptions, x: number, y: number, t: number, pressure: number | null) {
    this.o = o
    this.brush = { x, y, t }
    this.pointer = { x, y }
    this.width = this.target(0, pressure)
    this.out.push([x, y, o.radius * this.width])
  }

  /** The string's length, font units. */
  private get lazy(): number {
    return this.o.on && !this.o.erase ? (this.o.strength * 26) / this.o.pxPerUnit : 0
  }

  /** Width factor for a speed (screen px per ms) or a pen pressure. */
  private target(speed: number, pressure: number | null): number {
    if (this.o.erase) return 1
    if (pressure !== null) return 0.3 + 0.95 * pressure
    if (!this.o.on) return 1
    return Math.min(1.2, Math.max(0.45, 1.2 - 0.3 * speed))
  }

  move(x: number, y: number, t: number, pressure: number | null): void {
    this.pointer = { x, y }
    const d = dist(this.pointer, this.brush)
    const lazy = this.lazy
    if (d <= lazy) return
    const k = (d - lazy) / d
    const next = { x: this.brush.x + (x - this.brush.x) * k, y: this.brush.y + (y - this.brush.y) * k, t }
    this.step(next, pressure)
  }

  private step(next: { x: number; y: number; t: number }, pressure: number | null): void {
    const moved = dist(next, this.brush)
    if (moved * this.o.pxPerUnit < 0.5) return
    const dt = Math.max(1, next.t - this.brush.t)
    const speed = (moved * this.o.pxPerUnit) / dt
    // Eased, so the width breathes instead of flickering.
    const ease = pressure !== null ? 0.5 : 0.2
    this.width += (this.target(speed, pressure) - this.width) * ease
    this.brush = next
    this.out.push([next.x, next.y, this.o.radius * this.width])
  }

  /** The stroke so far, to draw while the button is down. */
  current(): StrokePoint[] {
    return this.out
  }

  /** The finished stroke. The stabiliser catches up with the pointer first. */
  finish(t: number): StrokePoint[] {
    const d = dist(this.pointer, this.brush)
    if (d > 0) {
      const steps = Math.ceil((d * this.o.pxPerUnit) / 4)
      const from = { ...this.brush }
      for (let i = 1; i <= steps; i++) {
        const k = i / steps
        this.step({ x: from.x + (this.pointer.x - from.x) * k, y: from.y + (this.pointer.y - from.y) * k, t: t + i }, null)
      }
    }
    let pts = this.out
    if (!this.o.on || this.o.erase) return pts
    if (nearlyStraight(pts, this.o.strength)) pts = line(pts[0]!, pts[pts.length - 1]!, this.o.radius)
    else pts = chaikin(chaikin(pts))
    return taper(thin(pts))
  }
}

/** A straight stroke between two points, sampled so it can taper. */
export function line(a: StrokePoint, b: StrokePoint, radius: number, samples = 16): StrokePoint[] {
  const out: StrokePoint[] = []
  for (let i = 0; i <= samples; i++) {
    const k = i / samples
    out.push([a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, radius])
  }
  return out
}

/** The end of a straight line from `a` towards `b`, its angle snapped to 15°. */
export function snapAngle(a: { x: number; y: number }, b: { x: number; y: number }): { x: number; y: number } {
  const len = dist(a, b)
  const step = Math.PI / 12
  const angle = Math.round(Math.atan2(b.y - a.y, b.x - a.x) / step) * step
  return { x: a.x + Math.cos(angle) * len, y: a.y + Math.sin(angle) * len }
}

/** `y` moved onto the nearest guide closer than `tolerance`. */
export function snapToGuides(y: number, guides: number[], tolerance: number): number {
  let best = y
  let gap = tolerance
  for (const g of guides) {
    if (Math.abs(g - y) < gap) {
      gap = Math.abs(g - y)
      best = g
    }
  }
  return best
}

/** Mirrored across the vertical line x = axis. */
export function mirror(points: StrokePoint[], axis: number): StrokePoint[] {
  return points.map(([x, y, r]) => [2 * axis - x, y, r])
}

/** Corner cutting: each pass rounds the polyline; ends stay put. */
export function chaikin(pts: StrokePoint[]): StrokePoint[] {
  if (pts.length < 3) return pts
  const out: StrokePoint[] = [pts[0]!]
  for (let i = 0; i < pts.length - 1; i++) {
    const a = pts[i]!
    const b = pts[i + 1]!
    out.push([a[0] * 0.75 + b[0] * 0.25, a[1] * 0.75 + b[1] * 0.25, a[2] * 0.75 + b[2] * 0.25])
    out.push([a[0] * 0.25 + b[0] * 0.75, a[1] * 0.25 + b[1] * 0.75, a[2] * 0.25 + b[2] * 0.75])
  }
  out.push(pts[pts.length - 1]!)
  return out
}

/** Points closer than a fifth of the radius add nothing. */
function thin(pts: StrokePoint[]): StrokePoint[] {
  if (pts.length < 3) return pts
  const out: StrokePoint[] = [pts[0]!]
  for (let i = 1; i < pts.length - 1; i++) {
    const p = pts[i]!
    const q = out[out.length - 1]!
    if (Math.hypot(p[0] - q[0], p[1] - q[1]) >= Math.max(1, p[2] * 0.2)) out.push(p)
  }
  out.push(pts[pts.length - 1]!)
  return out
}

/** Both ends thinner, like a pen that lands and lifts. */
export function taper(pts: StrokePoint[]): StrokePoint[] {
  if (pts.length < 2) return pts
  const along = [0]
  for (let i = 1; i < pts.length; i++) {
    along.push(along[i - 1]! + Math.hypot(pts[i]![0] - pts[i - 1]![0], pts[i]![1] - pts[i - 1]![1]))
  }
  const total = along[along.length - 1]!
  const radius = Math.max(...pts.map((p) => p[2]))
  const span = Math.min(total * 0.2, radius * 5)
  if (span <= 0) return pts
  return pts.map((p, i) => {
    const edge = Math.min(along[i]!, total - along[i]!) / span
    const s = Math.min(1, edge)
    const k = 0.3 + 0.7 * s * s * (3 - 2 * s)
    return [p[0], p[1], p[2] * k]
  })
}

/** Whether a stroke is a shaky straight line: no point strays from the chord
 *  by more than a few percent of its length. Stronger assist forgives more. */
export function nearlyStraight(pts: StrokePoint[], strength: number): boolean {
  if (pts.length < 3) return false
  const a = pts[0]!
  const b = pts[pts.length - 1]!
  const len = Math.hypot(b[0] - a[0], b[1] - a[1])
  if (len < a[2] * 6) return false
  const limit = len * (0.015 + 0.025 * strength)
  for (const p of pts) {
    const off = Math.abs((p[0] - a[0]) * (b[1] - a[1]) - (p[1] - a[1]) * (b[0] - a[0])) / len
    if (off > limit) return false
  }
  return true
}

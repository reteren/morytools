/**
 * Brush strokes through perfect-freehand (MIT, github.com/steveruizok/perfect-freehand),
 * the library behind perfect-freehand-example.vercel.app: the pointer path
 * becomes the outline of a stroke whose width changes along it.
 *
 * The width is ours, not the library's simulation: the brush is the Size
 * slider, made thinner only by speed (its own slider) and by a pen's
 * pressure; the library draws exactly that (thinning 1, the factor as
 * pressure). Streamline, smoothing and tapers are the library's.
 *
 * A mouse moved fast reports few points far apart; joined by straight
 * segments they gave the stroke corners. The samples are first joined by a
 * centripetal Catmull–Rom curve, a point every couple of pixels.
 *
 * Input points are screen pixels, as on the example site, so the feel does
 * not change with zoom; the outline is converted to font units by the caller.
 */

import { getStroke, type StrokeOptions } from 'perfect-freehand'

export interface PenSettings {
  assist: boolean
  /** 0..0.99: how far the line lags behind the pointer, smoothing the hand. */
  streamline: number
  /** 0..0.99: how soft the outline's edges are. */
  smoothing: number
  /** Taper lengths, font units (0: round cap). */
  taperStart: number
  taperEnd: number
  /** Width from speed: faster is thinner. */
  simulatePressure: boolean
  /** 0..1: how much thinner a fast stroke gets (1: down to a sixth). */
  speed: number
}

/** The author's choice (2.10.1). */
export const DEFAULT_PEN: PenSettings = {
  assist: true,
  streamline: 0.64,
  smoothing: 0.5,
  taperStart: 160,
  taperEnd: 70,
  simulatePressure: true,
  speed: 0.7,
}

/** A pointer sample: screen x, y and pressure (0.5 when the device has none). */
export type InputPoint = [number, number, number]

/** Speed, screen px per ms, at which a stroke is as thin as the slider allows. */
const FAST = 2.2
/** How much a pen's pressure changes the width (a mouse has none). */
const PRESSURE = 0.6
/** Spacing of the points of the smoothed path, screen px. */
const STEP = 2

/**
 * Width factor of every sample (1: the brush size): pen pressure and speed
 * (through its slider); speed is eased so the width breathes.
 */
export function widths(input: InputPoint[], times: number[] | null, pen: PenSettings, realPressure: boolean): number[] {
  let v = 0
  return input.map((p, i) => {
    const fromPressure = realPressure ? 1 - PRESSURE * (1 - 2 * p[2]) : 1
    let fromSpeed = 1
    if (pen.simulatePressure && times && i > 0) {
      const q = input[i - 1]!
      const dt = Math.max(1, times[i]! - times[i - 1]!)
      v += (Math.hypot(p[0] - q[0], p[1] - q[1]) / dt - v) * 0.35
      const k = Math.min(1, v / FAST)
      fromSpeed = 1 - pen.speed * 0.85 * k * k * (3 - 2 * k)
    }
    return Math.max(0.05, fromPressure * fromSpeed)
  })
}

/**
 * The outline of a stroke, screen pixels. `size` is the brush diameter in
 * screen pixels, `pxPerUnit` converts tapers; `times` are the samples'
 * timestamps (null for a ruler line); `eraser` draws an even line; `last`
 * once the button is up.
 */
export function strokeOutline(
  input: InputPoint[],
  pen: PenSettings,
  o: {
    size: number
    pxPerUnit: number
    times: number[] | null
    realPressure: boolean
    eraser: boolean
    last: boolean
    straight?: boolean
  },
): [number, number][] {
  if (!pen.assist || o.eraser) {
    const even: StrokeOptions = { size: o.size, thinning: 0, streamline: 0, smoothing: 0.5, simulatePressure: false, last: o.last }
    return getStroke(o.straight ? input : smoothPath(input), even) as [number, number][]
  }
  const w = widths(input, o.straight ? null : o.times, pen, o.realPressure)
  // With thinning 1 the library's radius is size × pressure: half the factor
  // gives the brush size as the diameter at factor 1.
  const weighted = input.map((p, i): InputPoint => [p[0], p[1], Math.min(1, w[i]! * 0.5)])
  const points = o.straight ? weighted : smoothPath(weighted)
  const options: StrokeOptions = {
    size: o.size,
    thinning: 1,
    streamline: o.straight ? 0 : pen.streamline,
    smoothing: pen.smoothing,
    simulatePressure: false,
    start: { cap: true, taper: pen.taperStart * o.pxPerUnit },
    end: { cap: true, taper: pen.taperEnd * o.pxPerUnit },
    last: o.last,
  }
  return getStroke(points, options) as [number, number][]
}

/**
 * The samples joined by a centripetal Catmull–Rom curve (no loops or
 * overshoot where points bunch up), resampled about every `STEP` px; the
 * third value is interpolated along.
 */
export function smoothPath(pts: InputPoint[]): InputPoint[] {
  // Points on top of each other add nothing and break the curve's knots.
  const p: InputPoint[] = []
  for (const q of pts) {
    const last = p[p.length - 1]
    if (!last || Math.hypot(q[0] - last[0], q[1] - last[1]) > 0.5) p.push(q)
    else last[2] = q[2]
  }
  if (p.length < 3) return p
  const out: InputPoint[] = [p[0]!]
  for (let i = 0; i < p.length - 1; i++) {
    const p0 = p[Math.max(0, i - 1)]!
    const p1 = p[i]!
    const p2 = p[i + 1]!
    const p3 = p[Math.min(p.length - 1, i + 2)]!
    const knot = (a: InputPoint, b: InputPoint) => Math.max(1e-4, Math.sqrt(Math.hypot(b[0] - a[0], b[1] - a[1])))
    const t1 = knot(p0, p1)
    const t2 = t1 + knot(p1, p2)
    const t3 = t2 + knot(p2, p3)
    const n = Math.min(64, Math.max(1, Math.ceil(Math.hypot(p2[0] - p1[0], p2[1] - p1[1]) / STEP)))
    for (let k = 1; k <= n; k++) {
      const t = t1 + ((t2 - t1) * k) / n
      const lerp = (a: InputPoint, b: InputPoint, ta: number, tb: number): InputPoint => {
        const u = tb === ta ? 0 : (t - ta) / (tb - ta)
        return [a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u, a[2] + (b[2] - a[2]) * u]
      }
      // Barry–Goldman pyramid; the outer knots are 0 and t3.
      const a1 = lerp(p0, p1, 0, t1)
      const a2 = lerp(p1, p2, t1, t2)
      const a3 = lerp(p2, p3, t2, t3)
      const b1 = lerp(a1, a2, 0, t2)
      const b2 = lerp(a2, a3, t1, t3)
      const c = lerp(b1, b2, t1, t2)
      // The width follows the samples straight, never overshooting.
      const u = k / n
      out.push([c[0], c[1], p1[2] + (p2[2] - p1[2]) * u])
    }
  }
  return out
}

/** `count + 1` samples of a straight line, screen pixels, even pressure. */
export function straight(a: [number, number], b: [number, number], count = 24): InputPoint[] {
  const out: InputPoint[] = []
  for (let i = 0; i <= count; i++) {
    const k = i / count
    out.push([a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, 0.5])
  }
  return out
}

/** The end of a straight line from `a` towards `b`, its angle snapped to 15°. */
export function snapAngle(a: { x: number; y: number }, b: { x: number; y: number }): { x: number; y: number } {
  const len = Math.hypot(b.x - a.x, b.y - a.y)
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
export function mirrorOutline(points: [number, number][], axis: number): [number, number][] {
  return points.map(([x, y]) => [2 * axis - x, y])
}

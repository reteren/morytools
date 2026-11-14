/**
 * Brush strokes through perfect-freehand (MIT, github.com/steveruizok/perfect-freehand),
 * the library behind perfect-freehand-example.vercel.app: the pointer path
 * becomes the outline of a stroke whose width changes along it.
 *
 * The width is ours, not the library's simulation: perfect-freehand lets
 * speed act only through thinning, so with little thinning a fast stroke
 * looked like a slow one. Here every sample gets a width factor from pen
 * pressure (scaled by thinning) times one from speed (scaled by its own
 * slider), and the library draws exactly that (thinning 1, the factor as
 * pressure). Streamline, smoothing and tapers are the library's.
 *
 * Input points are screen pixels, as on the example site, so the feel does
 * not change with zoom; the outline is converted to font units by the caller.
 */

import { getStroke, type StrokeOptions } from 'perfect-freehand'

export interface PenSettings {
  assist: boolean
  /** 0..0.99: how much pen pressure changes the width. */
  thinning: number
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
  thinning: 0.03,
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

/**
 * Width factor of every sample (1: the brush size): pen pressure through
 * thinning, speed through its slider; speed is eased so the width breathes.
 */
export function widths(input: InputPoint[], times: number[] | null, pen: PenSettings, realPressure: boolean): number[] {
  let v = 0
  return input.map((p, i) => {
    const fromPressure = realPressure ? 1 - pen.thinning * (1 - 2 * p[2]) : 1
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
    return getStroke(input, even) as [number, number][]
  }
  const w = widths(input, o.straight ? null : o.times, pen, o.realPressure)
  // With thinning 1 the library's radius is size × pressure: half the factor
  // gives the brush size as the diameter at factor 1.
  const points = input.map((p, i): InputPoint => [p[0], p[1], Math.min(1, w[i]! * 0.5)])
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

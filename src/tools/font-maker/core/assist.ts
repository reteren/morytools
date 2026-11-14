/**
 * Brush strokes through perfect-freehand (MIT, github.com/steveruizok/perfect-freehand),
 * the library behind perfect-freehand-example.vercel.app: the pointer path
 * becomes the outline of a pressure-sensitive stroke. Hand assist on gives
 * its full set (thinning by speed or pen pressure, streamline, smoothing,
 * tapers); off gives an even line that follows the pointer exactly.
 *
 * Input points are screen pixels, as on the example site, so the feel does
 * not change with zoom; the outline is converted to font units by the caller.
 */

import { getStroke, type StrokeOptions } from 'perfect-freehand'

export interface PenSettings {
  assist: boolean
  /** -0.99..0.99: how much speed or pressure changes the width. */
  thinning: number
  /** 0..0.99: how far the line lags behind the pointer, smoothing the hand. */
  streamline: number
  /** 0..0.99: how soft the outline's edges are. */
  smoothing: number
  /** Taper lengths, font units (0: round cap). */
  taperStart: number
  taperEnd: number
  /** Width from speed when there is no pen pressure. */
  simulatePressure: boolean
}

export const DEFAULT_PEN: PenSettings = {
  assist: true,
  thinning: 0.5,
  streamline: 0.5,
  smoothing: 0.5,
  taperStart: 0,
  taperEnd: 0,
  simulatePressure: true,
}

/** A pointer sample: screen x, y and pressure (0.5 when the device has none). */
export type InputPoint = [number, number, number]

/**
 * The outline of a stroke, screen pixels. `size` is the brush diameter in
 * screen pixels, `pxPerUnit` converts tapers; `pen` true when the pressure
 * is real; `eraser` draws an even line; `last` once the button is up.
 */
export function strokeOutline(
  input: InputPoint[],
  pen: PenSettings,
  o: { size: number; pxPerUnit: number; realPressure: boolean; eraser: boolean; last: boolean; straight?: boolean },
): [number, number][] {
  const assist = pen.assist && !o.eraser
  const options: StrokeOptions = assist
    ? {
        size: o.size,
        thinning: pen.thinning,
        streamline: o.straight ? 0 : pen.streamline,
        smoothing: pen.smoothing,
        simulatePressure: !o.realPressure && !o.straight && pen.simulatePressure,
        start: { cap: true, taper: pen.taperStart * o.pxPerUnit },
        end: { cap: true, taper: pen.taperEnd * o.pxPerUnit },
        last: o.last,
      }
    : { size: o.size, thinning: 0, streamline: 0, smoothing: 0.5, simulatePressure: false, last: o.last }
  return getStroke(input, options) as [number, number][]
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

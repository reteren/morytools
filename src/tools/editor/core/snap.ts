// Snapping (author, 2026-11-06: "when I scale or move the frame, let it
// stick to other objects and to the canvas edges").
//
// While a layer, a lifted selection or a transform box is dragged, its edges
// and centre stick to the canvas's edges and centre and to the edges and
// centres of the other visible layers' pixels, within a few screen pixels.
// The lines it sticks to are drawn as guides. Ctrl held while dragging turns
// snapping off, as in Photoshop.
//
// Edges and centre lines are two switches in Settings › Editor (author,
// 2026-11-11: "the centre one I am not sure I will keep"), both on by default.

import type { Rect } from './mask'

export interface SnapTargets {
  xs: number[]
  ys: number[]
}

export interface Snapped {
  dx: number
  dy: number
  /** Guide lines in document coordinates (the targets that caught). */
  gx: number | null
  gy: number | null
}

/** Screen pixels within which an edge is caught. */
export const SNAP_PX = 7

/** Which lines of a rectangle take part: its edges, its centre lines, or both. */
export interface SnapKinds {
  edges: boolean
  centers: boolean
}

export const ALL_LINES: SnapKinds = { edges: true, centers: true }

/** Lines of a rectangle: both edges and/or the centre. */
export function linesOf(r: Rect, kinds: SnapKinds = ALL_LINES): { xs: number[]; ys: number[] } {
  const xs: number[] = []
  const ys: number[] = []
  if (kinds.edges) {
    xs.push(r.x, r.x + r.width)
    ys.push(r.y, r.y + r.height)
  }
  if (kinds.centers) {
    xs.push(r.x + r.width / 2)
    ys.push(r.y + r.height / 2)
  }
  return { xs, ys }
}

export function targetsFrom(rects: Rect[], kinds: SnapKinds = ALL_LINES): SnapTargets {
  const xs = new Set<number>()
  const ys = new Set<number>()
  for (const r of rects) {
    const l = linesOf(r, kinds)
    l.xs.forEach((v) => xs.add(v))
    l.ys.forEach((v) => ys.add(v))
  }
  return { xs: [...xs], ys: [...ys] }
}

/** The nearest target to any of `lines` within `tol`: how far to move, and to which line. */
function nearest(lines: number[], targets: number[], tol: number): { d: number; at: number } | null {
  let best: { d: number; at: number } | null = null
  for (const v of lines) {
    for (const t of targets) {
      const d = t - v
      if (Math.abs(d) <= tol && (!best || Math.abs(d) < Math.abs(best.d))) best = { d, at: t }
    }
  }
  return best
}

/** How to shift a rectangle (moved as a whole) so one of its lines meets a target, per axis. */
export function snapMove(r: Rect, targets: SnapTargets, tol: number, kinds: SnapKinds = ALL_LINES): Snapped {
  const l = linesOf(r, kinds)
  const x = nearest(l.xs, targets.xs, tol)
  const y = nearest(l.ys, targets.ys, tol)
  return { dx: x?.d ?? 0, dy: y?.d ?? 0, gx: x?.at ?? null, gy: y?.at ?? null }
}

/** As snapMove, for only the given lines (the edges a resize handle moves). */
export function snapLines(xs: number[], ys: number[], targets: SnapTargets, tol: number): Snapped {
  const x = nearest(xs, targets.xs, tol)
  const y = nearest(ys, targets.ys, tol)
  return { dx: x?.d ?? 0, dy: y?.d ?? 0, gx: x?.at ?? null, gy: y?.at ?? null }
}

/** Bounds of the pixels with any opacity, or null for an empty canvas. */
export function opaqueBounds(c: HTMLCanvasElement): Rect | null {
  const w = c.width
  const h = c.height
  if (!w || !h) return null
  const g = c.getContext('2d', { willReadFrequently: true })
  if (!g) return null
  const d = g.getImageData(0, 0, w, h).data
  let x0 = w
  let y0 = h
  let x1 = -1
  let y1 = -1
  for (let y = 0; y < h; y++) {
    const row = y * w * 4
    let first = -1
    for (let x = 0; x < w; x++) if (d[row + x * 4 + 3]) { first = x; break }
    if (first < 0) continue
    let last = first
    for (let x = w - 1; x > first; x--) if (d[row + x * 4 + 3]) { last = x; break }
    if (first < x0) x0 = first
    if (last > x1) x1 = last
    if (y < y0) y0 = y
    y1 = y
  }
  return x1 < 0 ? null : { x: x0, y: y0, width: x1 - x0 + 1, height: y1 - y0 + 1 }
}

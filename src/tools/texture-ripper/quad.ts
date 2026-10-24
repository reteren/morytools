// Quadrilateral geometry for Texture Ripper, in source-image pixels.
// Corner order is TL, TR, BR, BL of the flat result: edges 0–1 and 2–3 run
// along its width ("u"), edges 1–2 and 3–0 along its height ("v").

import type { RipPoint } from '../../lib/types'

export type Quad = [RipPoint, RipPoint, RipPoint, RipPoint]

const dist = (a: RipPoint, b: RipPoint) => Math.hypot(a.x - b.x, a.y - b.y)

/** Corner `i` of a quad, indices wrapping around. */
export function at(q: Quad, i: number): RipPoint {
  return q[(i & 3) as 0 | 1 | 2 | 3]
}

/** Mirrors `texture_ripper::auto_size`: mean length of opposite edges. */
export function autoSize(q: Quad): { width: number; height: number } {
  return {
    width: Math.max(1, Math.round((dist(q[0], q[1]) + dist(q[3], q[2])) / 2)),
    height: Math.max(1, Math.round((dist(q[0], q[3]) + dist(q[1], q[2])) / 2)),
  }
}

export function rectQuad(a: RipPoint, b: RipPoint): Quad {
  const x0 = Math.min(a.x, b.x)
  const x1 = Math.max(a.x, b.x)
  const y0 = Math.min(a.y, b.y)
  const y1 = Math.max(a.y, b.y)
  return [
    { x: x0, y: y0 },
    { x: x1, y: y0 },
    { x: x1, y: y1 },
    { x: x0, y: y1 },
  ]
}

export function moveQuad(q: Quad, dx: number, dy: number): Quad {
  return q.map((p) => ({ x: p.x + dx, y: p.y + dy })) as Quad
}

export function withCorner(q: Quad, i: number, p: RipPoint): Quad {
  return q.map((c, j) => (j === i ? p : c)) as Quad
}

/**
 * Shift while dragging a corner: the quad stays a rectangle with its current
 * rotation, the opposite corner fixed.
 */
export function rectCorner(q: Quad, i: number, p: RipPoint): Quad {
  const o = (i + 2) % 4
  const c = at(q, o)
  const angle = Math.atan2(q[1].y - q[0].y, q[1].x - q[0].x) || 0
  const u = { x: Math.cos(angle), y: Math.sin(angle) }
  const v = { x: -u.y, y: u.x }
  const pu = (p.x - c.x) * u.x + (p.y - c.y) * u.y
  const pv = (p.x - c.x) * v.x + (p.y - c.y) * v.y
  const next = [...q] as Quad
  next[i] = { x: c.x + u.x * pu + v.x * pv, y: c.y + u.y * pu + v.y * pv }
  // The corner sharing i's width edge differs from the fixed one along v,
  // the corner sharing its height edge along u.
  next[i ^ 1] = { x: c.x + v.x * pv, y: c.y + v.y * pv }
  next[3 - i] = { x: c.x + u.x * pu, y: c.y + u.y * pu }
  return next
}

/** Even-odd point-in-polygon. */
export function insideQuad(q: Quad, p: RipPoint): boolean {
  let inside = false
  for (let i = 0, j = 3; i < 4; j = i++) {
    const a = at(q, i)
    const b = at(q, j)
    if (a.y > p.y !== b.y > p.y && p.x < ((b.x - a.x) * (p.y - a.y)) / (b.y - a.y) + a.x) inside = !inside
  }
  return inside
}

export function polygonPoints(q: RipPoint[]): string {
  return q.map((p) => `${p.x},${p.y}`).join(' ')
}

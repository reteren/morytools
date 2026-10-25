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

type Mat3 = [number, number, number, number, number, number, number, number, number]

/** Unit square → quad, the same closed form as `texture_ripper.rs` (Heckbert). */
function squareToQuad(q: Quad): Mat3 | null {
  const [p0, p1, p2, p3] = q
  const dx1 = p1.x - p2.x
  const dx2 = p3.x - p2.x
  const dx3 = p0.x - p1.x + p2.x - p3.x
  const dy1 = p1.y - p2.y
  const dy2 = p3.y - p2.y
  const dy3 = p0.y - p1.y + p2.y - p3.y
  let g = 0
  let h = 0
  if (Math.abs(dx3) > 1e-12 || Math.abs(dy3) > 1e-12) {
    const den = dx1 * dy2 - dx2 * dy1
    if (Math.abs(den) < 1e-12) return null
    g = (dx3 * dy2 - dx2 * dy3) / den
    h = (dx1 * dy3 - dx3 * dy1) / den
  }
  return [p1.x - p0.x + g * p1.x, p3.x - p0.x + h * p3.x, p0.x, p1.y - p0.y + g * p1.y, p3.y - p0.y + h * p3.y, p0.y, g, h, 1]
}

function invert([a, b, c, d, e, f, g, h, i]: Mat3): Mat3 | null {
  const A = e * i - f * h
  const B = -(d * i - f * g)
  const C = d * h - e * g
  const det = a * A + b * B + c * C
  if (Math.abs(det) < 1e-12) return null
  return [
    A / det,
    -(b * i - c * h) / det,
    (b * f - c * e) / det,
    B / det,
    (a * i - c * g) / det,
    -(a * f - c * d) / det,
    C / det,
    -(a * h - b * g) / det,
    (a * e - b * d) / det,
  ]
}

/**
 * CSS `matrix3d` that maps the source image so `q` lands on the rectangle
 * 0,0 – width,height: a live, GPU-drawn version of the Rust rectification.
 */
export function flattenTransform(q: Quad, width: number, height: number): string | null {
  const m = squareToQuad(q)
  const inv = m && invert(m)
  if (!inv) return null
  const s = [inv[0] * width, inv[1] * width, inv[2] * width, inv[3] * height, inv[4] * height, inv[5] * height, inv[6], inv[7], inv[8]]
  const n = s[8]!
  const [a, b, c, d, e, f, g, h] = s.map((v) => v / n) as Mat3
  return `matrix3d(${a},${d},0,${g},${b},${e},0,${h},0,0,1,0,${c},${f},0,1)`
}

export interface CornerRef {
  region: number
  corner: number
}

/** Corners of other regions within `radius` of `p`, nearest first. */
export function cornersNear(quads: Quad[], p: RipPoint, radius: number, skip: (ref: CornerRef) => boolean): CornerRef[] {
  const found: { ref: CornerRef; d: number }[] = []
  quads.forEach((q, region) =>
    q.forEach((c, corner) => {
      const d = Math.hypot(c.x - p.x, c.y - p.y)
      if (d <= radius && !skip({ region, corner })) found.push({ ref: { region, corner }, d })
    }),
  )
  return found.sort((x, y) => x.d - y.d).map((f) => f.ref)
}

/** `p`, moved onto the nearest corner of another region when close enough. */
export function snapPoint(quads: Quad[], p: RipPoint, radius: number, skip: (ref: CornerRef) => boolean): RipPoint {
  const near = cornersNear(quads, p, radius, skip)[0]
  return near ? { ...at(quads[near.region]!, near.corner) } : p
}

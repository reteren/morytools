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

// Plausible focal lengths in image diagonals and the guess when the quad
// cannot tell: mirrors FOCAL_* in texture_ripper.rs.
const FOCAL_MIN = 0.3
const FOCAL_MAX = 4
const FOCAL_GUESS = 0.7
const MAX_SIDE = 16384

type Vec3 = [number, number, number]
const cross = (a: Vec3, b: Vec3): Vec3 => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
const dot = (a: Vec3, b: Vec3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2]

/** Mirrors `texture_ripper::true_aspect`: width : height of the rectangle behind the quad. */
function trueAspect(q: Quad, imageW: number, imageH: number): number | null {
  const m = (p: RipPoint): Vec3 => [p.x - imageW / 2, p.y - imageH / 2, 1]
  const [m1, m2, m3, m4] = [m(q[0]), m(q[1]), m(q[3]), m(q[2])]
  const k2 = dot(cross(m1, m4), m3) / dot(cross(m2, m4), m3)
  const k3 = dot(cross(m1, m4), m2) / dot(cross(m3, m4), m2)
  const n2: Vec3 = [k2 * m2[0] - m1[0], k2 * m2[1] - m1[1], k2 - 1]
  const n3: Vec3 = [k3 * m3[0] - m1[0], k3 * m3[1] - m1[1], k3 - 1]
  const diag2 = imageW * imageW + imageH * imageH
  let f2 = -(n2[0] * n3[0] + n2[1] * n3[1]) / (n2[2] * n3[2])
  if (!(f2 >= FOCAL_MIN * FOCAL_MIN * diag2 && f2 <= FOCAL_MAX * FOCAL_MAX * diag2)) f2 = FOCAL_GUESS * FOCAL_GUESS * diag2
  const len = (n: Vec3) => Math.sqrt((n[0] * n[0] + n[1] * n[1]) / f2 + n[2] * n[2])
  const ratio = len(n2) / len(n3)
  return Number.isFinite(ratio) && ratio > 0 ? ratio : null
}

/**
 * Mirrors `texture_ripper::auto_size`: the real width : height from the
 * perspective, at no less than the mean length of opposite edges per side.
 */
export function autoSize(q: Quad, imageW: number, imageH: number): { width: number; height: number } {
  let w = Math.max(1, (dist(q[0], q[1]) + dist(q[3], q[2])) / 2)
  let h = Math.max(1, (dist(q[0], q[3]) + dist(q[1], q[2])) / 2)
  const found = trueAspect(q, imageW, imageH)
  if (found !== null) {
    const ratio = Math.min(Math.max(found, w / h / 4), (w / h) * 4)
    if (w / h < ratio) w = h * ratio
    else h = w / ratio
  }
  const fit = Math.min(1, MAX_SIDE / Math.max(w, h))
  return { width: Math.max(1, Math.round(w * fit)), height: Math.max(1, Math.round(h * fit)) }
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

/** `p`, kept on the picture: a corner past its edge would rip empty, transparent pixels. */
export function clampPoint(p: RipPoint, width: number, height: number): RipPoint {
  return { x: Math.min(Math.max(p.x, 0), width), y: Math.min(Math.max(p.y, 0), height) }
}

/** `q` moved by up to (dx, dy), stopping where a corner would leave the picture. */
export function moveQuadInside(q: Quad, dx: number, dy: number, width: number, height: number): Quad {
  const xs = q.map((p) => p.x)
  const ys = q.map((p) => p.y)
  const x = Math.min(Math.max(dx, -Math.min(...xs)), width - Math.max(...xs))
  const y = Math.min(Math.max(dy, -Math.min(...ys)), height - Math.max(...ys))
  return moveQuad(q, x, y)
}

export function withCorner(q: Quad, i: number, p: RipPoint): Quad {
  return q.map((c, j) => (j === i ? p : c)) as Quad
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
  // Scale so w = 1 in the middle of the quad. The browser draws only points
  // with w > 0; scaling by w at the picture's corner flipped the sign for a
  // quad across the plane's vanishing line from that corner, and the preview
  // came out empty.
  const cx = (q[0].x + q[1].x + q[2].x + q[3].x) / 4
  const cy = (q[0].y + q[1].y + q[2].y + q[3].y) / 4
  const n = s[6]! * cx + s[7]! * cy + s[8]!
  if (!Number.isFinite(n) || Math.abs(n) < 1e-12) return null
  const [a, b, c, d, e, f, g, h, i] = s.map((v) => v / n) as Mat3
  return `matrix3d(${a},${d},0,${g},${b},${e},0,${h},0,0,1,0,${c},${f},0,${i})`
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

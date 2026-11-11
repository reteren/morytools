import type { Rect } from './mask'

export interface Affine {
  a: number
  b: number
  c: number
  d: number
  e: number
  f: number
}

export type Handle = 'nw' | 'n' | 'ne' | 'e' | 'se' | 's' | 'sw' | 'w' | 'rotate' | 'move'
export interface TransformState {
  /** Original rectangle in document coordinates, before applying m. */
  box: Rect
  /** Maps original document coordinates to transformed document coordinates. */
  m: Affine
}

type Point = { x: number; y: number }

export function identity(): Affine {
  return { a: 1, b: 0, c: 0, d: 1, e: 0, f: 0 }
}

/** Composition a * b: apply b first, then a. */
export function multiply(a: Affine, b: Affine): Affine {
  return {
    a: a.a * b.a + a.c * b.b,
    b: a.b * b.a + a.d * b.b,
    c: a.a * b.c + a.c * b.d,
    d: a.b * b.c + a.d * b.d,
    e: a.a * b.e + a.c * b.f + a.e,
    f: a.b * b.e + a.d * b.f + a.f,
  }
}

/** Singular and non-finite matrices have no inverse. */
export function invert(m: Affine): Affine | null {
  const det = m.a * m.d - m.b * m.c
  if (det === 0 || !Object.values(m).every(Number.isFinite)) return null
  const result = {
    a: m.d / det,
    b: -m.b / det,
    c: -m.c / det,
    d: m.a / det,
    e: (m.c * m.f - m.d * m.e) / det,
    f: (m.b * m.e - m.a * m.f) / det,
  }
  return Object.values(result).every(Number.isFinite) ? result : null
}

export function apply(m: Affine, p: Point): Point {
  return { x: m.a * p.x + m.c * p.y + m.e, y: m.b * p.x + m.d * p.y + m.f }
}

export function fromBox(box: Rect): TransformState {
  if (!Object.values(box).every(Number.isFinite) || box.width < 0 || box.height < 0) {
    throw new RangeError('Invalid transform box')
  }
  return { box: { ...box }, m: identity() }
}

export function corners(state: TransformState): [Point, Point, Point, Point] {
  const { x, y, width: w, height: h } = state.box
  return [
    apply(state.m, { x, y }),
    apply(state.m, { x: x + w, y }),
    apply(state.m, { x: x + w, y: y + h }),
    apply(state.m, { x, y: y + h }),
  ]
}

/** Rotate handle sits rotateOffsetPx screen pixels outside the transformed top edge. */
export function handlePoints(state: TransformState, zoom = 1, rotateOffsetPx = 24): Record<Handle, Point> {
  const [nw, ne, se, sw] = corners(state)
  const middle = (a: Point, b: Point): Point => ({ x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 })
  const n = middle(nw, ne),
    s = middle(sw, se),
    move = middle(n, s)
  const edgeX = ne.x - nw.x,
    edgeY = ne.y - nw.y
  const length = Math.hypot(edgeX, edgeY)
  let nx = length > 0 ? edgeY / length : 0,
    ny = length > 0 ? -edgeX / length : -1
  if (nx * (move.x - n.x) + ny * (move.y - n.y) > 0) {
    nx = -nx
    ny = -ny
  }
  const offset = rotateOffsetPx / (Number.isFinite(zoom) && zoom > 0 ? zoom : 1)
  return {
    nw,
    n,
    ne,
    e: middle(ne, se),
    se,
    s,
    sw,
    w: middle(nw, sw),
    move,
    rotate: { x: n.x + nx * offset, y: n.y + ny * offset },
  }
}

export function hitHandle(state: TransformState, p: Point, zoom: number, tolerancePx = 6): Handle | null {
  if (!Number.isFinite(p.x) || !Number.isFinite(p.y)) return null
  const handles = handlePoints(state, zoom)
  const tolerance = Math.max(0, tolerancePx) / (Number.isFinite(zoom) && zoom > 0 ? zoom : 1)
  let nearest: Handle | null = null,
    distance = tolerance * tolerance
  const order: Handle[] = ['rotate', 'nw', 'ne', 'se', 'sw', 'n', 'e', 's', 'w']
  for (const handle of order) {
    const q = handles[handle],
      d = (p.x - q.x) ** 2 + (p.y - q.y) ** 2
    if (d <= distance) {
      distance = d
      nearest = handle
    }
  }
  if (nearest) return nearest
  const inverse = invert(state.m)
  if (!inverse) return null
  const local = apply(inverse, p),
    b = state.box
  return local.x >= b.x && local.y >= b.y && local.x <= b.x + b.width && local.y <= b.y + b.height ? 'move' : null
}

/** Pure pointer-down-relative drag: always supply the original state and pointer position. */
export function drag(
  start: TransformState,
  handle: Handle,
  from: Point,
  to: Point,
  mods: { shift: boolean; alt: boolean },
): TransformState {
  const result = { box: { ...start.box }, m: { ...start.m } }
  if (![from.x, from.y, to.x, to.y].every(Number.isFinite)) return result
  let dx = to.x - from.x,
    dy = to.y - from.y
  if (handle === 'move') {
    if (mods.shift) {
      if (Math.abs(dx) >= Math.abs(dy)) dy = 0
      else dx = 0
    }
    result.m.e += dx
    result.m.f += dy
    return result
  }
  const b = start.box,
    center = { x: b.x + b.width / 2, y: b.y + b.height / 2 }
  if (handle === 'rotate') {
    const c = apply(start.m, center)
    if (Math.hypot(from.x - c.x, from.y - c.y) === 0 || Math.hypot(to.x - c.x, to.y - c.y) === 0) return result
    let angle = Math.atan2(to.y - c.y, to.x - c.x) - Math.atan2(from.y - c.y, from.x - c.x)
    if (mods.shift) {
      const initial = Math.atan2(start.m.b, start.m.a),
        step = Math.PI / 12
      angle = Math.round((initial + angle) / step) * step - initial
    }
    const cos = Math.cos(angle),
      sin = Math.sin(angle)
    result.m = multiply(
      { a: cos, b: sin, c: -sin, d: cos, e: c.x - cos * c.x + sin * c.y, f: c.y - sin * c.x - cos * c.y },
      start.m,
    )
    return result
  }
  const inverse = invert(start.m)
  if (!inverse) return result
  const first = apply(inverse, from),
    last = apply(inverse, to)
  dx = last.x - first.x
  dy = last.y - first.y
  const horizontal = handle.includes('w') ? -1 : handle.includes('e') ? 1 : 0
  const vertical = handle.includes('n') ? -1 : handle.includes('s') ? 1 : 0
  const anchor = mods.alt
    ? center
    : {
        x: horizontal < 0 ? b.x + b.width : horizontal > 0 ? b.x : center.x,
        y: vertical < 0 ? b.y + b.height : vertical > 0 ? b.y : center.y,
      }
  const vx = (horizontal * b.width) / (mods.alt ? 2 : 1)
  const vy = (vertical * b.height) / (mods.alt ? 2 : 1)
  let sx = vx === 0 ? 1 : 1 + dx / vx,
    sy = vy === 0 ? 1 : 1 + dy / vy
  if (horizontal !== 0 && vertical !== 0 && !mods.shift) {
    // Project the dragged diagonal onto its original direction in document space.
    const wx = start.m.a * vx + start.m.c * vy,
      wy = start.m.b * vx + start.m.d * vy
    const length2 = wx * wx + wy * wy
    sx = sy = length2 === 0 ? 1 : 1 + ((to.x - from.x) * wx + (to.y - from.y) * wy) / length2
  }
  result.m = multiply(start.m, { a: sx, b: 0, c: 0, d: sy, e: anchor.x * (1 - sx), f: anchor.y * (1 - sy) })
  return result
}

export function transformedBounds(state: TransformState): Rect {
  const points = corners(state)
  // Snap roundoff near exact integer corners before outward rounding.
  const clean = (v: number): number => (Math.abs(v - Math.round(v)) < 1e-9 ? Math.round(v) : v)
  const x = Math.floor(clean(Math.min(...points.map((p) => p.x))))
  const y = Math.floor(clean(Math.min(...points.map((p) => p.y))))
  return {
    x,
    y,
    width: Math.ceil(clean(Math.max(...points.map((p) => p.x)))) - x,
    height: Math.ceil(clean(Math.max(...points.map((p) => p.y)))) - y,
  }
}

/** Distance from p to the transformed box in document units: 0 inside it. */
export function distanceToBox(state: TransformState, p: Point): number {
  if (!Number.isFinite(p.x) || !Number.isFinite(p.y)) return Infinity
  const inverse = invert(state.m)
  if (inverse) {
    const local = apply(inverse, p),
      b = state.box
    if (local.x >= b.x && local.y >= b.y && local.x <= b.x + b.width && local.y <= b.y + b.height) return 0
  }
  const q = corners(state)
  let best = Infinity
  for (let i = 0; i < 4; i++) {
    const a = q[i]!,
      c = q[(i + 1) % 4]!
    const vx = c.x - a.x,
      vy = c.y - a.y
    const length2 = vx * vx + vy * vy
    const k = length2 === 0 ? 0 : Math.max(0, Math.min(1, ((p.x - a.x) * vx + (p.y - a.y) * vy) / length2))
    best = Math.min(best, Math.hypot(p.x - (a.x + vx * k), p.y - (a.y + vy * k)))
  }
  return best
}

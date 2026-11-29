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
  /**
   * Distort (Ctrl + a handle, as in Photoshop; author, 3.0.7): the box's
   * corners moved freely, nw, ne, se, sw in document coordinates. When set
   * it wins over `m`: the picture follows the perspective (homography) that
   * takes the box onto these four points.
   */
  quad?: Quad | null
}

export type Point = { x: number; y: number }
export type Quad = [Point, Point, Point, Point]

/** u, v in 0..1 over the box -> document, and back: a 3 x 3 projective map. */
export interface Homography {
  a: number
  b: number
  c: number
  d: number
  e: number
  f: number
  g: number
  h: number
}

/** The perspective that takes the unit square's corners (0,0) (1,0) (1,1) (0,1) onto `q`. */
export function squareToQuad(q: Quad): Homography {
  const [p0, p1, p2, p3] = q
  const sx = p0.x - p1.x + p2.x - p3.x
  const sy = p0.y - p1.y + p2.y - p3.y
  if (Math.abs(sx) < 1e-12 && Math.abs(sy) < 1e-12) {
    return { a: p1.x - p0.x, b: p3.x - p0.x, c: p0.x, d: p1.y - p0.y, e: p3.y - p0.y, f: p0.y, g: 0, h: 0 }
  }
  const dx1 = p1.x - p2.x,
    dx2 = p3.x - p2.x,
    dy1 = p1.y - p2.y,
    dy2 = p3.y - p2.y
  const den = dx1 * dy2 - dx2 * dy1 || 1e-12
  const g = (sx * dy2 - dx2 * sy) / den
  const h = (dx1 * sy - sx * dy1) / den
  return {
    a: p1.x - p0.x + g * p1.x,
    b: p3.x - p0.x + h * p3.x,
    c: p0.x,
    d: p1.y - p0.y + g * p1.y,
    e: p3.y - p0.y + h * p3.y,
    f: p0.y,
    g,
    h,
  }
}

export function project(H: Homography, u: number, v: number): Point {
  const w = H.g * u + H.h * v + 1
  return { x: (H.a * u + H.b * v + H.c) / w, y: (H.d * u + H.e * v + H.f) / w }
}

/** The inverse map (document -> u, v), or null when the quad folds flat. */
export function invertHomography(H: Homography): Homography | null {
  const { a, b, c, d, e, f, g, h } = H
  const A = e - f * h,
    B = c * h - b,
    C = b * f - c * e
  const D = f * g - d,
    E = a - c * g,
    F = c * d - a * f
  const G = d * h - e * g,
    Hh = b * g - a * h,
    I = a * e - b * d
  if (Math.abs(I) < 1e-12) return null
  const k = 1 / I
  const r = { a: A * k, b: B * k, c: C * k, d: D * k, e: E * k, f: F * k, g: G * k, h: Hh * k }
  return Object.values(r).every(Number.isFinite) ? r : null
}

/** Whether a point is inside a quad (any winding). */
export function insideQuad(q: Quad, p: Point): boolean {
  let inside = false
  for (let i = 0, j = 3; i < 4; j = i++) {
    const a = q[i]!,
      b = q[j]!
    if (a.y > p.y !== b.y > p.y && p.x < ((b.x - a.x) * (p.y - a.y)) / (b.y - a.y) + a.x) inside = !inside
  }
  return inside
}

/** The inside angle at corner `i` of a quad, in degrees. */
export function cornerAngle(q: Quad, i: number): number {
  const p = q[i]!,
    prev = q[(i + 3) % 4]!,
    next = q[(i + 1) % 4]!
  const a = Math.atan2(prev.y - p.y, prev.x - p.x)
  const b = Math.atan2(next.y - p.y, next.x - p.x)
  let d = Math.abs(((b - a) * 180) / Math.PI) % 360
  if (d > 180) d = 360 - d
  return d
}

/** Which corner a handle is: 0 nw, 1 ne, 2 se, 3 sw; -1 for the others. */
export function cornerIndex(handle: Handle): number {
  return ['nw', 'ne', 'se', 'sw'].indexOf(handle)
}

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
  if (state.quad) return [{ ...state.quad[0] }, { ...state.quad[1] }, { ...state.quad[2] }, { ...state.quad[3] }]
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
  if (state.quad) return insideQuad(state.quad, p) ? 'move' : null
  const inverse = invert(state.m)
  if (!inverse) return null
  const local = apply(inverse, p),
    b = state.box
  return local.x >= b.x && local.y >= b.y && local.x <= b.x + b.width && local.y <= b.y + b.height ? 'move' : null
}

export type ResizeCursor = 'ew-resize' | 'nwse-resize' | 'ns-resize' | 'nesw-resize'

/**
 * The cursor over a scale handle, as in Photoshop: the double arrow that lies
 * nearest the way the handle pulls, as the frame is turned, mirrored or
 * distorted now. A corner follows its own two edges, not the line from the
 * middle: it stays diagonal on a long thin frame.
 */
export function resizeCursor(state: TransformState, handle: Exclude<Handle, 'rotate' | 'move'>): ResizeCursor {
  const upright = { nw: [-1, -1], n: [0, -1], ne: [1, -1], e: [1, 0], se: [1, 1], s: [0, 1], sw: [-1, 1], w: [-1, 0] } as const
  const q = corners(state)
  // Half a thousandth of a pixel is no edge: a frame squeezed flat keeps its upright arrows.
  const unit = (from: Point, to: Point): Point | null => {
    const d = Math.hypot(to.x - from.x, to.y - from.y)
    return d > 5e-4 ? { x: (to.x - from.x) / d, y: (to.y - from.y) / d } : null
  }
  let dir: Point = { x: upright[handle][0], y: upright[handle][1] }
  const i = cornerIndex(handle)
  if (i >= 0) {
    const p = q[i]!
    const a = unit(q[(i + 3) % 4]!, p)
    const b = unit(q[(i + 1) % 4]!, p)
    if (a && b && Math.hypot(a.x + b.x, a.y + b.y) > 1e-6) dir = { x: a.x + b.x, y: a.y + b.y }
  } else {
    const at = handlePoints(state)
    const across = { n: at.s, e: at.w, s: at.n, w: at.e }[handle as 'n' | 'e' | 's' | 'w']
    dir = unit(across, at[handle]) ?? dir
  }
  const step = ((Math.round(Math.atan2(dir.y, dir.x) / (Math.PI / 4)) % 4) + 4) % 4
  return (['ew-resize', 'nwse-resize', 'ns-resize', 'nesw-resize'] as const)[step]!
}

/** Pure pointer-down-relative drag: always supply the original state and pointer position. */
export function drag(
  start: TransformState,
  handle: Handle,
  from: Point,
  to: Point,
  mods: { shift: boolean; alt: boolean; ctrl?: boolean },
): TransformState {
  const result: TransformState = { box: { ...start.box }, m: { ...start.m }, quad: start.quad ? corners(start) : null }
  if (![from.x, from.y, to.x, to.y].every(Number.isFinite)) return result
  let dx = to.x - from.x,
    dy = to.y - from.y
  if ((mods.ctrl && handle !== 'move' && handle !== 'rotate') || start.quad) return distort(start, handle, from, to, mods)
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

/**
 * Ctrl + a corner moves that corner alone, Ctrl + a side moves its two corners
 * together (Photoshop's Distort). Once distorted, the box keeps its four free
 * corners: moving shifts them, the ring turns them round their middle, and a
 * handle without Ctrl scales them from the opposite side (Alt: the middle).
 */
function distort(start: TransformState, handle: Handle, from: Point, to: Point, mods: { shift: boolean; alt: boolean; ctrl?: boolean }): TransformState {
  const q = corners(start)
  const dx = to.x - from.x,
    dy = to.y - from.y
  const done = (quad: Quad): TransformState => ({ box: { ...start.box }, m: { ...start.m }, quad })
  const mid = { x: (q[0].x + q[1].x + q[2].x + q[3].x) / 4, y: (q[0].y + q[1].y + q[2].y + q[3].y) / 4 }
  if (handle === 'move') {
    let mx = dx,
      my = dy
    if (mods.shift) {
      if (Math.abs(mx) >= Math.abs(my)) my = 0
      else mx = 0
    }
    return done(q.map((p) => ({ x: p.x + mx, y: p.y + my })) as Quad)
  }
  if (handle === 'rotate') {
    let angle = Math.atan2(to.y - mid.y, to.x - mid.x) - Math.atan2(from.y - mid.y, from.x - mid.x)
    if (mods.shift) angle = Math.round(angle / (Math.PI / 12)) * (Math.PI / 12)
    const cos = Math.cos(angle),
      sin = Math.sin(angle)
    return done(q.map((p) => ({ x: mid.x + (p.x - mid.x) * cos - (p.y - mid.y) * sin, y: mid.y + (p.x - mid.x) * sin + (p.y - mid.y) * cos })) as Quad)
  }
  const corner = cornerIndex(handle)
  const side = ['n', 'e', 's', 'w'].indexOf(handle)
  if (mods.ctrl) {
    const moved = q.map((p) => ({ ...p })) as Quad
    // n: nw ne, e: ne se, s: se sw, w: sw nw.
    const which = corner >= 0 ? [corner] : [side, (side + 1) % 4]
    for (const i of which) moved[i] = { x: q[i]!.x + dx, y: q[i]!.y + dy }
    return done(moved)
  }
  // Scale the free corners from the opposite corner or side (Alt: from the middle).
  const opposite = corner >= 0 ? q[(corner + 2) % 4]! : (() => {
    const a = q[(side + 2) % 4]!,
      b = q[(side + 3) % 4]!
    return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 }
  })()
  const anchor = mods.alt ? mid : opposite
  const vx = from.x - anchor.x,
    vy = from.y - anchor.y
  const length2 = vx * vx + vy * vy
  if (length2 === 0) return done(q)
  let sx: number, sy: number
  if (corner >= 0 && !mods.shift) {
    sx = sy = 1 + ((to.x - from.x) * vx + (to.y - from.y) * vy) / length2
  } else if (corner >= 0) {
    sx = Math.abs(vx) < 1e-9 ? 1 : (to.x - anchor.x) / vx
    sy = Math.abs(vy) < 1e-9 ? 1 : (to.y - anchor.y) / vy
  } else {
    // A side stretches along the line from its opposite side.
    const k = 1 + ((to.x - from.x) * vx + (to.y - from.y) * vy) / length2
    const ux = vx / Math.sqrt(length2),
      uy = vy / Math.sqrt(length2)
    return done(q.map((p) => {
      const along = (p.x - anchor.x) * ux + (p.y - anchor.y) * uy
      return { x: p.x + ux * along * (k - 1), y: p.y + uy * along * (k - 1) }
    }) as Quad)
  }
  return done(q.map((p) => ({ x: anchor.x + (p.x - anchor.x) * sx, y: anchor.y + (p.y - anchor.y) * sy })) as Quad)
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
  const inverse = state.quad ? null : invert(state.m)
  if (state.quad && insideQuad(state.quad, p)) return 0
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

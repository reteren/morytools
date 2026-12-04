// Smart objects (author, 2026-11-26: "объединить слои и потом зайти в них как
// смарт объект и отдельно редактировать вне первоначального холста").
//
// A smart object is a layer of kind 'smart' whose pixels are a rendering of
// its contents: a stack of layers on a canvas of their own. The contents never
// change in place; editing them makes new contents with the same id, and every
// layer that shows that id is rebuilt from it. The placement is the four
// corners where the contents' rectangle lands, so scaling down and up again
// draws from the contents each time and loses nothing, as in Photoshop.

import { ctx2d, Layer, newCanvas } from './doc.svelte'
import { warpCanvas } from './distort'
import { contentBounds } from './layerxform'
import { styleActive, styleMargin } from './layerstyle'
import type { Rect } from './mask'
import { apply, project, squareToQuad, type Affine, type Point, type Quad } from './transform'

/** What smart objects with the same id show. Never mutated: an edit makes a new one. */
export interface SmartContents {
  /** Shared by copies (Ctrl+J): editing the contents of one changes all of them. */
  readonly id: number
  readonly width: number
  readonly height: number
  /** In the contents' own coordinates, 0, 0 at the top left of its canvas. */
  readonly layers: Layer[]
  /** The contents flattened, width x height: what placements draw. */
  readonly picture: HTMLCanvasElement
}

/** Where a smart object layer shows its contents. */
export interface SmartPlacement {
  readonly contents: SmartContents
  /**
   * The corners nw, ne, se, sw of the contents' rectangle, relative to the
   * layer's x, y. Relative, so the move tool moves the object without
   * knowing about it.
   */
  readonly quad: Quad
}

let nextContentsId = 1

/** A fresh contents id (a project's own ids are replaced by fresh ones when it opens). */
export function newContentsId(): number {
  return nextContentsId++
}

export function makeContents(layers: Layer[], width: number, height: number, picture: HTMLCanvasElement, id = newContentsId()): SmartContents {
  return { id, width, height, layers, picture }
}

/** The rectangle 0, 0, width, height as a quad. */
export function boxQuad(width: number, height: number, x = 0, y = 0): Quad {
  return [
    { x, y },
    { x: x + width, y },
    { x: x + width, y: y + height },
    { x, y: y + height },
  ]
}

function shifted(q: Quad, dx: number, dy: number): Quad {
  return q.map((p) => ({ x: p.x + dx, y: p.y + dy })) as Quad
}

/** The placement in document coordinates. */
export function docQuadOf(l: Layer): Quad {
  if (!l.smart) throw new Error('not a smart object')
  return shifted(l.smart.quad, l.x, l.y)
}

/** True when the four corners are an affine image of a rectangle (no perspective). */
export function isParallelogram(q: Quad): boolean {
  const ex = q[1].x + q[3].x - q[0].x - q[2].x
  const ey = q[1].y + q[3].y - q[0].y - q[2].y
  return Math.abs(ex) < 1e-6 && Math.abs(ey) < 1e-6
}

/** The affine map taking the rectangle 0, 0, w, h onto the first three corners of `q`. */
export function quadAffine(q: Quad, w: number, h: number): Affine {
  return {
    a: (q[1].x - q[0].x) / w,
    b: (q[1].y - q[0].y) / w,
    c: (q[3].x - q[0].x) / h,
    d: (q[3].y - q[0].y) / h,
    e: q[0].x,
    f: q[0].y,
  }
}

/** Whole-pixel box around a quad (corners a hair off an integer snap to it). */
export function quadBounds(q: Quad): Rect {
  const clean = (v: number): number => (Math.abs(v - Math.round(v)) < 1e-6 ? Math.round(v) : v)
  const xs = q.map((p) => clean(p.x))
  const ys = q.map((p) => clean(p.y))
  const x = Math.floor(Math.min(...xs))
  const y = Math.floor(Math.min(...ys))
  return { x, y, width: Math.max(1, Math.ceil(Math.max(...xs)) - x), height: Math.max(1, Math.ceil(Math.max(...ys)) - y) }
}

/** The contents' picture drawn onto `q` (document coordinates), on a canvas of the quad's bounds. */
export function renderPlaced(picture: HTMLCanvasElement, q: Quad): { canvas: HTMLCanvasElement; x: number; y: number } {
  const r = quadBounds(q)
  const out = newCanvas(r.width, r.height)
  if (isParallelogram(q)) {
    const m = quadAffine(q, picture.width, picture.height)
    const g = ctx2d(out)
    g.setTransform(m.a, m.b, m.c, m.d, m.e - r.x, m.f - r.y)
    g.imageSmoothingEnabled = true
    g.imageSmoothingQuality = 'high'
    g.drawImage(picture, 0, 0)
  } else {
    const warped = warpCanvas(picture, { x: 0, y: 0, width: picture.width, height: picture.height }, q, r)
    if (warped) ctx2d(out).drawImage(warped, 0, 0)
  }
  return { canvas: out, x: r.x, y: r.y }
}

/** A new smart object layer like `from` (name, visibility, opacity, blend, lock) showing `contents` at `q`. */
export function placedLayer(from: Layer, contents: SmartContents, q: Quad): Layer {
  const r = renderPlaced(contents.picture, q)
  const n = new Layer(from.name, r.canvas.width, r.canvas.height, r.x, r.y)
  n.ctx.drawImage(r.canvas, 0, 0)
  n.kind = 'smart'
  n.smart = { contents, quad: shifted(q, -r.x, -r.y) }
  n.visible = from.visible
  n.opacity = from.opacity
  n.blend = from.blend
  n.locked = from.locked
  n.style = from.style
  return n
}

/** The smart object moved by `t` (document coordinates), drawn again from its contents. */
export function mapSmart(l: Layer, t: Affine): Layer {
  if (!l.smart) throw new Error('not a smart object')
  return placedLayer(l, l.smart.contents, docQuadOf(l).map((p) => apply(t, p)) as Quad)
}

/**
 * A placement for contents whose canvas changed from `from` to `to` (a canvas
 * size or crop inside): the same mapping, extended over the new rectangle
 * from its top left corner, so the pixels keep their scale.
 */
export function remapQuad(q: Quad, from: { width: number; height: number }, to: { width: number; height: number }): Quad {
  if (from.width === to.width && from.height === to.height) return q
  const H = squareToQuad(q)
  const u = to.width / from.width
  const v = to.height / from.height
  const at = (s: number, t: number): Point => project(H, s, t)
  return [at(0, 0), at(u, 0), at(u, v), at(0, v)]
}

/** Every smart object layer under `layers` (groups included) that shows contents `id`. */
export function instances(layers: Layer[], id: number): Layer[] {
  const out: Layer[] = []
  const visit = (nodes: Layer[]): void => {
    for (const l of nodes) {
      if (l.smart?.contents.id === id) out.push(l)
      if (l.kind === 'group') visit(l.children)
    }
  }
  visit(layers)
  return out
}

/**
 * What a set of layers covers, document coordinates, off-canvas pixels
 * included, with what their styles draw around them. Fills, gradients and
 * live filters have no edge of their own: they cover the document.
 */
export function layersBounds(layers: Layer[], width: number, height: number): Rect | null {
  let r: Rect | null = null
  const add = (b: Rect | null): void => {
    if (!b) return
    if (!r) {
      r = { ...b }
      return
    }
    const x0 = Math.min(r.x, b.x)
    const y0 = Math.min(r.y, b.y)
    const x1 = Math.max(r.x + r.width, b.x + b.width)
    const y1 = Math.max(r.y + r.height, b.y + b.height)
    r = { x: x0, y: y0, width: x1 - x0, height: y1 - y0 }
  }
  const visit = (nodes: Layer[]): void => {
    for (const l of nodes) {
      if (l.kind === 'group') visit(l.children)
      else if (l.kind === 'raster' || l.kind === 'smart' || l.kind === 'text' || l.baked) {
        const b = contentBounds(l)
        const m = b && styleActive(l.style) ? styleMargin(l.style) : 0
        add(b && { x: b.x - m, y: b.y - m, width: b.width + 2 * m, height: b.height + 2 * m })
      }
      else add({ x: 0, y: 0, width, height })
    }
  }
  visit(layers)
  return r
}

/**
 * A deep copy of `l` moved from the document (`from` wide and high) into a
 * space whose origin is the document's (dx, dy) and which is `to` in size:
 * positions, masks, fills and gradient centres follow.
 */
export function relocated(l: Layer, dx: number, dy: number, from: { width: number; height: number }, to: { width: number; height: number }): Layer {
  const n = l.clone(l.name)
  const move = (layer: Layer): void => {
    layer.x += dx
    layer.y += dy
    if (layer.mask) {
      const m = newCanvas(to.width, to.height)
      ctx2d(m).drawImage(layer.mask, dx, dy)
      layer.mask = m
    }
    if (layer.kind === 'fill') {
      const c = newCanvas(to.width, to.height)
      const g = ctx2d(c)
      g.fillStyle = layer.fillColor
      g.fillRect(0, 0, to.width, to.height)
      layer.setCanvas(c, 0, 0)
    }
    if (layer.kind === 'gradient' && layer.gradientValue) {
      const c = layer.gradientValue.params.center ?? { x: from.width / 2, y: from.height / 2 }
      layer.gradientValue = { ...layer.gradientValue, params: { ...layer.gradientValue.params, center: { x: c.x + dx, y: c.y + dy } } }
    }
    for (const child of layer.children) move(child)
  }
  move(n)
  return n
}

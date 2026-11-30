// Image-menu operations on single layers (author, 2026-11-05: Image size,
// rotate and flip act on the picked layers, not on the whole document).
// Each function returns a new Layer, so the caller swaps it in with one
// docEdit and undo is a swap of lists, like the rest of core/ops.ts.
//
// The pixels turn about the layer's content, not about its canvas: a small
// picture on a big transparent layer flips in place instead of jumping to the
// far corner of the document.

import { ctx2d, Layer, newCanvas } from './doc.svelte'
import type { Rect } from './mask'
import { docQuadOf, mapSmart, quadBounds } from './smart'
import { mapText } from './text'
import type { Affine } from './transform'

/**
 * A smart object or a text turned by `t` about the middle of what it shows:
 * drawn again from its contents or its words.
 */
function smartAbout(l: Layer, t: (cx: number, cy: number) => Affine): Layer {
  if (l.text) return mapText(l, t(l.x + l.width / 2, l.y + l.height / 2))
  const r = quadBounds(docQuadOf(l))
  return mapSmart(l, t(r.x + r.width / 2, r.y + r.height / 2))
}

/** Tight box of the non-transparent pixels of a layer, document coordinates; null when it is empty. */
export function contentBounds(l: Layer): Rect | null {
  const d = l.ctx.getImageData(0, 0, l.width, l.height).data
  let x0 = l.width
  let y0 = l.height
  let x1 = -1
  let y1 = -1
  for (let y = 0; y < l.height; y++) {
    const row = y * l.width * 4
    for (let x = 0; x < l.width; x++) {
      if (d[row + x * 4 + 3] === 0) continue
      if (x < x0) x0 = x
      if (x > x1) x1 = x
      if (y < y0) y0 = y
      y1 = y
    }
  }
  if (x1 < 0) return null
  return { x: l.x + x0, y: l.y + y0, width: x1 - x0 + 1, height: y1 - y0 + 1 }
}

/** A layer with the same properties as `l` and the pixels of `canvas` at (x, y). */
function rebuilt(l: Layer, canvas: HTMLCanvasElement, x: number, y: number): Layer {
  const n = new Layer(l.name, canvas.width, canvas.height, x, y)
  n.ctx.drawImage(canvas, 0, 0)
  n.visible = l.visible
  n.opacity = l.opacity
  n.blend = l.blend
  n.locked = l.locked
  n.style = l.style
  return n
}

/** The content of a layer cropped to its bounds; null when the layer is empty. */
function trimmed(l: Layer): { canvas: HTMLCanvasElement; rect: Rect } | null {
  const r = contentBounds(l)
  if (!r) return null
  const c = newCanvas(r.width, r.height)
  ctx2d(c).drawImage(l.canvas, l.x - r.x, l.y - r.y)
  return { canvas: c, rect: r }
}

/** Quarter turns clockwise about the centre of the layer's content. */
export function rotateLayer(l: Layer, quarterTurns: 1 | 2 | 3): Layer | null {
  if (l.smart || l.text) {
    const cos = [1, 0, -1, 0][quarterTurns]!
    const sin = [0, 1, 0, -1][quarterTurns]!
    return smartAbout(l, (cx, cy) => ({ a: cos, b: sin, c: -sin, d: cos, e: cx - cos * cx + sin * cy, f: cy - sin * cx - cos * cy }))
  }
  const t = trimmed(l)
  if (!t) return null
  const { canvas: src, rect } = t
  const swap = quarterTurns !== 2
  const c = newCanvas(swap ? src.height : src.width, swap ? src.width : src.height)
  const g = ctx2d(c)
  g.translate(c.width / 2, c.height / 2)
  g.rotate((quarterTurns * Math.PI) / 2)
  g.drawImage(src, -src.width / 2, -src.height / 2)
  const cx = rect.x + rect.width / 2
  const cy = rect.y + rect.height / 2
  return rebuilt(l, c, Math.round(cx - c.width / 2), Math.round(cy - c.height / 2))
}

/** Mirror of the layer's content in place. */
export function flipLayer(l: Layer, horizontal: boolean): Layer | null {
  if (l.smart || l.text) return smartAbout(l, (cx, cy) => (horizontal ? { a: -1, b: 0, c: 0, d: 1, e: 2 * cx, f: 0 } : { a: 1, b: 0, c: 0, d: -1, e: 0, f: 2 * cy }))
  const t = trimmed(l)
  if (!t) return null
  const { canvas: src, rect } = t
  const c = newCanvas(src.width, src.height)
  const g = ctx2d(c)
  if (horizontal) {
    g.translate(c.width, 0)
    g.scale(-1, 1)
  } else {
    g.translate(0, c.height)
    g.scale(1, -1)
  }
  g.drawImage(src, 0, 0)
  return rebuilt(l, c, rect.x, rect.y)
}

/** The layer's content scaled by (sx, sy) about `origin` (document coordinates). */
export function scaleLayer(l: Layer, sx: number, sy: number, origin: { x: number; y: number }, smooth: boolean): Layer | null {
  const scale = { a: sx, b: 0, c: 0, d: sy, e: origin.x - sx * origin.x, f: origin.y - sy * origin.y }
  if (l.smart) return mapSmart(l, scale)
  if (l.text) return mapText(l, scale)
  const t = trimmed(l)
  if (!t) return null
  const { canvas: src, rect } = t
  const c = newCanvas(Math.max(1, Math.round(src.width * sx)), Math.max(1, Math.round(src.height * sy)))
  const g = ctx2d(c)
  g.imageSmoothingEnabled = smooth
  g.imageSmoothingQuality = 'high'
  g.drawImage(src, 0, 0, c.width, c.height)
  return rebuilt(l, c, Math.round(origin.x + (rect.x - origin.x) * sx), Math.round(origin.y + (rect.y - origin.y) * sy))
}

/** Smallest rect holding all of `rects`. */
export function unionRects(rects: Rect[]): Rect | null {
  if (rects.length === 0) return null
  const x0 = Math.min(...rects.map((r) => r.x))
  const y0 = Math.min(...rects.map((r) => r.y))
  const x1 = Math.max(...rects.map((r) => r.x + r.width))
  const y1 = Math.max(...rects.map((r) => r.y + r.height))
  return { x: x0, y: y0, width: x1 - x0, height: y1 - y0 }
}

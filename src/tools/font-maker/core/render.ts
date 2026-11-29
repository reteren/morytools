/**
 * Drawing glyphs on a canvas. Font units are y up; the canvas is y down.
 * Strokes are painted the way Rust paints them for the font (chains of
 * discs as the hulls of each two neighbours; outlines, from an imported
 * font or the brush of 2.9.9–3.3.9, filled non-zero), so what you see is
 * what you get.
 */

import type { FontStroke } from '../../../lib/types'

/** Font units → canvas pixels: `x * scale + ox`, `oy - y * scale`. */
export interface View {
  ox: number
  oy: number
  scale: number
}

export const toScreen = (v: View, x: number, y: number): [number, number] => [v.ox + x * v.scale, v.oy - y * v.scale]
export const toUnits = (v: View, sx: number, sy: number): [number, number] => [(sx - v.ox) / v.scale, (v.oy - sy) / v.scale]

/** A filled outline in font units; an eraser cuts it out of what is under it. */
export function paintOutline(ctx: CanvasRenderingContext2D, v: View, outline: [number, number][], erase: boolean, color: string): void {
  if (outline.length < 3) return
  ctx.save()
  ctx.globalCompositeOperation = erase ? 'destination-out' : 'source-over'
  ctx.fillStyle = color
  ctx.beginPath()
  ctx.moveTo(...toScreen(v, outline[0]![0], outline[0]![1]))
  for (let i = 1; i < outline.length; i++) ctx.lineTo(...toScreen(v, outline[i]![0], outline[i]![1]))
  ctx.closePath()
  ctx.fill('nonzero')
  ctx.restore()
}

/** The thinnest disc a chain is painted with, canvas px. */
const MIN_RADIUS = 0.35

/** A disc as a closed subpath, turning the same way as `capsule`. */
function disc(path: CanvasPath, x: number, y: number, r: number): void {
  path.moveTo(x + r, y)
  path.arc(x, y, r, 0, Math.PI * 2)
}

/**
 * The hull of two discs: both discs and the two lines touching them. Always
 * the same turn, so subpaths filled non-zero add up to their union.
 */
function capsule(path: CanvasPath, ax: number, ay: number, ar: number, bx: number, by: number, br: number): void {
  const dx = bx - ax
  const dy = by - ay
  const d = Math.hypot(dx, dy)
  if (d <= Math.abs(ar - br) + 1e-6) {
    // One disc inside the other.
    if (ar >= br) disc(path, ax, ay, ar)
    else disc(path, bx, by, br)
    return
  }
  const th = Math.atan2(dy, dx)
  const al = Math.acos((ar - br) / d)
  path.moveTo(ax + ar * Math.cos(th + al), ay + ar * Math.sin(th + al))
  path.arc(ax, ay, ar, th + al, th - al + Math.PI * 2)
  path.arc(bx, by, br, th - al, th + al)
  path.closePath()
}

/**
 * Adds a chain of discs `[x, y, radius]` to the current path, mapped by
 * `x * sx + ox`, `y * sy + oy` (radius times |sx|). Fill it non-zero.
 */
export function chainPath(path: CanvasPath, pts: readonly (readonly number[])[], ox = 0, oy = 0, sx = 1, sy = 1): void {
  if (pts.length === 0) return
  const k = Math.abs(sx)
  const at = (p: readonly number[]): [number, number, number] => [ox + p[0]! * sx, oy + p[1]! * sy, Math.max(MIN_RADIUS, p[2]! * k)]
  let [ax, ay, ar] = at(pts[0]!)
  if (pts.length === 1) {
    disc(path, ax, ay, ar)
    return
  }
  for (let i = 1; i < pts.length; i++) {
    const [bx, by, br] = at(pts[i]!)
    capsule(path, ax, ay, ar, bx, by, br)
    ax = bx
    ay = by
    ar = br
  }
}

/** A brush stroke: points `[x, y, radius]` in font units. */
export function paintChain(ctx: CanvasRenderingContext2D, v: View, points: [number, number, number][], erase: boolean, color: string): void {
  if (points.length === 0) return
  ctx.save()
  ctx.globalCompositeOperation = erase ? 'destination-out' : 'source-over'
  ctx.fillStyle = color
  ctx.beginPath()
  chainPath(ctx, points, v.ox, v.oy, v.scale, -v.scale)
  ctx.fill('nonzero')
  ctx.restore()
}

/** Every stroke of a glyph in order. */
export function paintStrokes(ctx: CanvasRenderingContext2D, v: View, strokes: FontStroke[], color: string): void {
  for (const s of strokes) {
    if (s.outline?.length >= 3) paintOutline(ctx, v, s.outline, s.erase, color)
    else paintChain(ctx, v, s.points, s.erase, color)
  }
}

/** Pixel mode: filled cells, `cell` font units each. */
export function paintCells(ctx: CanvasRenderingContext2D, v: View, cells: Iterable<[number, number]>, cell: number, color: string): void {
  ctx.fillStyle = color
  for (const [cx, cy] of cells) {
    const [x0, y0] = toScreen(v, cx * cell, (cy + 1) * cell)
    const [x1, y1] = toScreen(v, (cx + 1) * cell, cy * cell)
    // Snapped to whole pixels so neighbouring cells meet without seams.
    ctx.fillRect(Math.round(x0), Math.round(y0), Math.round(x1) - Math.round(x0), Math.round(y1) - Math.round(y0))
  }
}

/** The bounding box of a glyph's ink, font units: [x0, y0, x1, y1], or null. */
export function inkBounds(strokes: FontStroke[]): [number, number, number, number] | null {
  let b: [number, number, number, number] | null = null
  const add = (x0: number, y0: number, x1: number, y1: number) => {
    b = b ? [Math.min(b[0], x0), Math.min(b[1], y0), Math.max(b[2], x1), Math.max(b[3], y1)] : [x0, y0, x1, y1]
  }
  for (const s of strokes) {
    if (s.erase) continue
    for (const [x, y, r] of s.points) add(x - r, y - r, x + r, y + r)
    for (const [x, y] of s.outline ?? []) add(x, y, x, y)
  }
  return b
}

/** A CSS custom property of the page, for canvas colours that follow the design. */
export function token(name: string, fallback: string): string {
  const v = getComputedStyle(document.documentElement).getPropertyValue(name).trim()
  return v || fallback
}

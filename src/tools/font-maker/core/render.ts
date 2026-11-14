/**
 * Drawing glyphs on a canvas. Font units are y up; the canvas is y down.
 * Strokes are painted the way Rust paints them for the font (outlines
 * filled non-zero; older strokes as round segments), so what you see is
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

/** A stroke from 2.9.8: points `[x, y, radius]` as round segments. */
function paintPoints(ctx: CanvasRenderingContext2D, v: View, points: [number, number, number][], erase: boolean, color: string): void {
  if (points.length === 0) return
  ctx.save()
  ctx.globalCompositeOperation = erase ? 'destination-out' : 'source-over'
  ctx.fillStyle = color
  ctx.strokeStyle = color
  ctx.lineCap = 'round'
  if (points.length === 1) {
    const [x, y] = toScreen(v, points[0]![0], points[0]![1])
    ctx.beginPath()
    ctx.arc(x, y, Math.max(0.5, points[0]![2] * v.scale), 0, Math.PI * 2)
    ctx.fill()
  }
  for (let i = 1; i < points.length; i++) {
    const a = points[i - 1]!
    const b = points[i]!
    ctx.lineWidth = Math.max(1, (a[2] + b[2]) * v.scale)
    ctx.beginPath()
    ctx.moveTo(...toScreen(v, a[0], a[1]))
    ctx.lineTo(...toScreen(v, b[0], b[1]))
    ctx.stroke()
  }
  ctx.restore()
}

/** Every stroke of a glyph in order. */
export function paintStrokes(ctx: CanvasRenderingContext2D, v: View, strokes: FontStroke[], color: string): void {
  for (const s of strokes) {
    if (s.outline?.length >= 3) paintOutline(ctx, v, s.outline, s.erase, color)
    else paintPoints(ctx, v, s.points, s.erase, color)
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

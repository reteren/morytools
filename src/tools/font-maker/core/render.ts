/**
 * Drawing glyphs on a canvas. Font units are y up; the canvas is y down.
 * Strokes are painted the way Rust paints them for the font (round segments
 * whose width follows the points' radii), so what you see is what you get.
 */

import type { FontStroke } from '../../../lib/types'
import type { StrokePoint } from './assist'

/** Font units → canvas pixels: `x * scale + ox`, `oy - y * scale`. */
export interface View {
  ox: number
  oy: number
  scale: number
}

export const toScreen = (v: View, x: number, y: number): [number, number] => [v.ox + x * v.scale, v.oy - y * v.scale]
export const toUnits = (v: View, sx: number, sy: number): [number, number] => [(sx - v.ox) / v.scale, (v.oy - sy) / v.scale]

/** One stroke in `color`; an eraser cuts out what is under it. */
export function paintStroke(ctx: CanvasRenderingContext2D, v: View, points: StrokePoint[], erase: boolean, color: string): void {
  if (points.length === 0) return
  ctx.save()
  ctx.globalCompositeOperation = erase ? 'destination-out' : 'source-over'
  ctx.fillStyle = color
  ctx.strokeStyle = color
  ctx.lineCap = 'round'
  ctx.lineJoin = 'round'
  const [x0, y0] = toScreen(v, points[0]![0], points[0]![1])
  if (points.length === 1) {
    ctx.beginPath()
    ctx.arc(x0, y0, Math.max(0.5, points[0]![2] * v.scale), 0, Math.PI * 2)
    ctx.fill()
    ctx.restore()
    return
  }
  const even = points.every((p) => Math.abs(p[2] - points[0]![2]) < 0.01)
  if (even) {
    ctx.lineWidth = Math.max(1, points[0]![2] * 2 * v.scale)
    ctx.beginPath()
    ctx.moveTo(x0, y0)
    for (const p of points) ctx.lineTo(...toScreen(v, p[0], p[1]))
    ctx.stroke()
  } else {
    for (let i = 1; i < points.length; i++) {
      const a = points[i - 1]!
      const b = points[i]!
      ctx.lineWidth = Math.max(1, (a[2] + b[2]) * v.scale)
      ctx.beginPath()
      ctx.moveTo(...toScreen(v, a[0], a[1]))
      ctx.lineTo(...toScreen(v, b[0], b[1]))
      ctx.stroke()
    }
  }
  ctx.restore()
}

/** Every stroke of a glyph in order. */
export function paintStrokes(ctx: CanvasRenderingContext2D, v: View, strokes: FontStroke[], color: string): void {
  for (const s of strokes) paintStroke(ctx, v, s.points, s.erase, color)
}

/** Pixel mode: filled cells, `cell` font units each. */
export function paintCells(ctx: CanvasRenderingContext2D, v: View, cells: [number, number][], cell: number, color: string): void {
  ctx.fillStyle = color
  const size = cell * v.scale
  for (const [cx, cy] of cells) {
    const [x, y] = toScreen(v, cx * cell, (cy + 1) * cell)
    ctx.fillRect(Math.floor(x), Math.floor(y), Math.ceil(size + (x - Math.floor(x))), Math.ceil(size + (y - Math.floor(y))))
  }
}

/** The bounding box of a glyph's ink, font units: [x0, y0, x1, y1], or null. */
export function inkBounds(strokes: FontStroke[]): [number, number, number, number] | null {
  let b: [number, number, number, number] | null = null
  for (const s of strokes) {
    if (s.erase) continue
    for (const [x, y, r] of s.points) {
      b = b ? [Math.min(b[0], x - r), Math.min(b[1], y - r), Math.max(b[2], x + r), Math.max(b[3], y + r)] : [x - r, y - r, x + r, y + r]
    }
  }
  return b
}

/** A CSS custom property of the page, for canvas colours that follow the design. */
export function token(name: string, fallback: string): string {
  const v = getComputedStyle(document.documentElement).getPropertyValue(name).trim()
  return v || fallback
}

// Text layers (D-105; author, 2026-11-30: "когда ты создаешь текст он
// находится в специальном формате и является вектором"). The pure half: where
// a text lands and how it is kept in a project. Drawing lives in core/text.ts.
//
// A text layer keeps its words and an affine map `m` from the text's own
// pixels (the box core/text.ts lays the lines out in, 0, 0 at its top left)
// to coordinates relative to the layer's x, y. Relative, so the move tool
// moves the text without knowing about it, as with smart objects. Scaling,
// turning, skewing and mirroring change `m`, and the letters are drawn again
// from the words each time, so they stay sharp.

import type { Rect } from './mask'
import { apply, invert, type Affine, type Point } from './transform'

export type TextAlign = 'left' | 'center' | 'right'

export interface TextData {
  value: string
  font: string
  size: number
  color: [number, number, number]
  align: TextAlign
}

/** What a text layer is made of. Never mutated: an edit makes a new layer. */
export interface TextPlacement {
  readonly data: TextData
  /** The text's own pixels -> coordinates relative to the layer's x, y. */
  readonly m: Affine
}

/** The map from the text's own pixels to the document. */
export function docAffine(p: TextPlacement, x: number, y: number): Affine {
  return { ...p.m, e: p.m.e + x, f: p.m.f + y }
}

/** A document map made relative to a layer at x, y. */
export function relativeTo(m: Affine, x: number, y: number): Affine {
  return { ...m, e: m.e - x, f: m.f - y }
}

function corners(m: Affine, w: number, h: number): Point[] {
  return [apply(m, { x: 0, y: 0 }), apply(m, { x: w, y: 0 }), apply(m, { x: w, y: h }), apply(m, { x: 0, y: h })]
}

/** Whole-pixel box round the text's w x h box under `m` (corners a hair off an integer snap to it). */
export function placedBounds(m: Affine, w: number, h: number): Rect {
  const clean = (v: number): number => (Math.abs(v - Math.round(v)) < 1e-6 ? Math.round(v) : v)
  const points = corners(m, w, h)
  const xs = points.map((p) => clean(p.x))
  const ys = points.map((p) => clean(p.y))
  const x = Math.floor(Math.min(...xs))
  const y = Math.floor(Math.min(...ys))
  return { x, y, width: Math.max(1, Math.ceil(Math.max(...xs)) - x), height: Math.max(1, Math.ceil(Math.max(...ys)) - y) }
}

export function sameAffine(a: Affine, b: Affine): boolean {
  return (['a', 'b', 'c', 'd', 'e', 'f'] as const).every((k) => Math.abs(a[k] - b[k]) < 1e-9)
}

/** True when a document point falls on the text's box (not just its bounds). */
export function insideText(m: Affine, w: number, h: number, p: Point): boolean {
  const back = invert(m)
  if (!back) return false
  const q = apply(back, p)
  return q.x >= 0 && q.y >= 0 && q.x < w && q.y < h
}

/** The CSS transform that lays the text box on screen like the text: its linear part only. */
export function linearCss(m: Affine): string {
  if (m.a === 1 && m.b === 0 && m.c === 0 && m.d === 1) return 'none'
  return `matrix(${m.a}, ${m.b}, ${m.c}, ${m.d}, 0, 0)`
}

/**
 * How far the options bar under a w x h text box moves when the box is drawn
 * through the linear part of `m`: from under the plain box to under the
 * lowest corner of the turned one, lined up with its leftmost corner.
 */
export function barShift(m: Affine, w: number, h: number): { x: number; y: number } {
  const points = corners({ ...m, e: 0, f: 0 }, w, h)
  return { x: Math.min(...points.map((p) => p.x)), y: Math.max(...points.map((p) => p.y)) - h }
}

/** The text in a project's layer params (the pixels are saved as well). */
export function textParams(p: TextPlacement): { text: TextData; textMatrix: number[] } {
  const { a, b, c, d, e, f } = p.m
  return { text: { ...p.data, color: [...p.data.color] }, textMatrix: [a, b, c, d, e, f] }
}

const ALIGNS: readonly string[] = ['left', 'center', 'right']

/** The text back from a project's layer params; null when anything is off (the layer opens as its pixels). */
export function readTextPlacement(params: unknown): TextPlacement | null {
  if (!params || typeof params !== 'object') return null
  const { text, textMatrix } = params as { text?: unknown; textMatrix?: unknown }
  if (!text || typeof text !== 'object') return null
  const { value, font, size, color, align } = text as Record<string, unknown>
  if (typeof value !== 'string' || typeof font !== 'string' || font === '' || font.length > 256) return null
  if (typeof size !== 'number' || !Number.isFinite(size) || size <= 0 || size > 10000) return null
  if (!Array.isArray(color) || color.length !== 3 || !color.every((v) => Number.isInteger(v) && v >= 0 && v <= 255)) return null
  if (typeof align !== 'string' || !ALIGNS.includes(align)) return null
  if (!Array.isArray(textMatrix) || textMatrix.length !== 6 || !textMatrix.every((v) => typeof v === 'number' && Number.isFinite(v))) return null
  const [a, b, c, d, e, f] = textMatrix as number[]
  if (Math.abs(a! * d! - b! * c!) < 1e-9) return null
  return {
    data: { value, font, size, color: [color[0], color[1], color[2]], align: align as TextAlign },
    m: { a: a!, b: b!, c: c!, d: d!, e: e!, f: f! },
  }
}

// PDF Editor helpers shared by the page grid, the page view and the tool:
// page plans (Organize) and marks (Edit, Sign) in visual points.

import type { PdfFont, PdfMark, PdfPage, PdfPageSource, Rgb } from '../../lib/types'
import { apply, type Affine, type TransformState } from '../editor/core/transform'

/** What a left drag or click on the page view does. */
export type PageTool = 'select' | 'text' | 'rect' | 'ellipse' | 'line' | 'ink' | 'place' | 'crop'

/** One page of the plan the grid edits; `key` survives reordering. */
export interface PlanEntry {
  key: string
  /** Pictures are made into a PDF first, so the grid never holds one. */
  source: Exclude<PdfPageSource, { kind: 'image' }>
}

/** Pictures the PDF Editor turns into pages (what the backend decodes). */
export const PICTURE_EXTENSIONS = ['png', 'jpg', 'jpeg', 'jfif', 'webp', 'bmp', 'tif', 'tiff', 'tga', 'ico', 'cur', 'dds', 'hdr', 'avif', 'heic', 'heif', 'psd', 'qoi', 'gif', 'apng']

let keyCounter = 0
export const newKey = () => `p${++keyCounter}`

/** The plan that changes nothing: every page of `path` in order. */
export function identityPlan(path: string, pages: PdfPage[]): PlanEntry[] {
  return pages.map((_, index) => ({ key: newKey(), source: { kind: 'page', path, index, rotate: 0 } }))
}

/** Whether `plan` still is `path`'s pages, in order and unturned. */
export function planIsIdentity(plan: PlanEntry[], path: string, count: number): boolean {
  return (
    plan.length === count &&
    plan.every((e, i) => e.source.kind === 'page' && e.source.path === path && e.source.index === i && e.source.rotate % 360 === 0)
  )
}

/** A4 portrait in points: the size of a blank page. */
export const A4 = { width: 595, height: 842 } as const

/** Size of a plan entry as shown, from the page sizes of its file. */
export function entrySize(e: PlanEntry, pagesOf: (path: string) => PdfPage[] | undefined): { width: number; height: number } {
  if (e.source.kind === 'blank') return { width: e.source.width, height: e.source.height }
  const p = pagesOf(e.source.path)?.[e.source.index]
  if (!p) return { ...A4 }
  const turned = ((e.source.rotate % 180) + 180) % 180 === 90
  return turned ? { width: p.height, height: p.width } : { width: p.width, height: p.height }
}

/** CSS font family the preview draws a mark's font with (the PDF gets the same Windows font). */
export function fontFamily(font: PdfFont): string {
  switch (font) {
    case 'serif':
      return "'Times New Roman', Georgia, serif"
    case 'mono':
      return "'Courier New', Consolas, monospace"
    case 'script':
      return "'Segoe Script', 'Ink Free', cursive"
    default:
      return 'Arial, "Segoe UI", sans-serif'
  }
}

export const css = (c: Rgb) => `rgb(${c[0]} ${c[1]} ${c[2]})`

export function hexToRgb(hex: string): Rgb {
  const n = parseInt(hex.slice(1), 16)
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255]
}

export const rgbToHex = (c: Rgb) => '#' + c.map((v) => v.toString(16).padStart(2, '0')).join('')

/** Width of a text mark, estimated (the PDF measures exactly). */
export function textWidth(text: string, size: number, font: PdfFont): number {
  const per = font === 'mono' ? 0.6 : font === 'script' ? 0.62 : 0.52
  return Math.max(1, [...text].length) * size * per
}

/** Box of a mark, unturned: x, y, width, height. */
export function bounds(m: PdfMark): { x: number; y: number; width: number; height: number } {
  switch (m.kind) {
    case 'text': {
      const w = textWidth(m.text, m.size, m.font)
      const x = m.anchor === 'center' ? m.x - w / 2 : m.anchor === 'right' ? m.x - w : m.x
      return { x, y: m.y - m.size * 0.8, width: w, height: m.size }
    }
    case 'line':
      return { x: Math.min(m.x1, m.x2), y: Math.min(m.y1, m.y2), width: Math.abs(m.x2 - m.x1), height: Math.abs(m.y2 - m.y1) }
    case 'ink': {
      const pts = m.strokes.flat()
      if (pts.length === 0) return { x: 0, y: 0, width: 0, height: 0 }
      const xs = pts.map((p) => p[0])
      const ys = pts.map((p) => p[1])
      const x = Math.min(...xs)
      const y = Math.min(...ys)
      return { x, y, width: Math.max(...xs) - x, height: Math.max(...ys) - y }
    }
    default:
      return { x: m.x, y: m.y, width: m.width, height: m.height }
  }
}

/** The point turned back by the mark's rotation, into the mark's unturned space. */
function unturn(m: PdfMark, p: [number, number]): [number, number] {
  if (!('rotation' in m) || !m.rotation) return p
  const b = bounds(m)
  const [cx, cy] = m.kind === 'text' ? [m.x, m.y] : [b.x + b.width / 2, b.y + b.height / 2]
  const a = (-m.rotation * Math.PI) / 180
  const dx = p[0] - cx
  const dy = p[1] - cy
  return [cx + dx * Math.cos(a) - dy * Math.sin(a), cy + dx * Math.sin(a) + dy * Math.cos(a)]
}

function toSegment(p: [number, number], a: [number, number], b: [number, number]): number {
  const vx = b[0] - a[0]
  const vy = b[1] - a[1]
  const len = vx * vx + vy * vy
  const t = len === 0 ? 0 : Math.max(0, Math.min(1, ((p[0] - a[0]) * vx + (p[1] - a[1]) * vy) / len))
  return Math.hypot(p[0] - (a[0] + t * vx), p[1] - (a[1] + t * vy))
}

/** Distance from `p` to the box (0 inside), padded by `pad`. */
export function toBox(m: PdfMark, p: [number, number], pad = 0): number {
  const b = bounds(m)
  const q = unturn(m, p)
  const dx = Math.max(b.x - pad - q[0], 0, q[0] - (b.x + b.width + pad))
  const dy = Math.max(b.y - pad - q[1], 0, q[1] - (b.y + b.height + pad))
  return Math.hypot(dx, dy)
}

/**
 * Distance from `p` to what is drawn: the line itself for lines, strokes and
 * unfilled shapes (their outline), the whole box for text, pictures and
 * filled shapes. Picks the object the pointer is nearest to.
 */
export function distanceTo(m: PdfMark, p: [number, number]): number {
  const q = unturn(m, p)
  switch (m.kind) {
    case 'line':
      return Math.max(0, toSegment(q, [m.x1, m.y1], [m.x2, m.y2]) - m.lineWidth / 2)
    case 'ink': {
      let best = Infinity
      for (const s of m.strokes) {
        if (s.length === 1) best = Math.min(best, Math.hypot(q[0] - s[0]![0], q[1] - s[0]![1]))
        for (let i = 1; i < s.length; i++) best = Math.min(best, toSegment(q, s[i - 1]!, s[i]!))
      }
      return Math.max(0, best - m.lineWidth / 2)
    }
    case 'rect':
    case 'ellipse': {
      if (m.fill) return toBox(m, p)
      const half = (m.lineWidth ?? 1) / 2
      if (m.kind === 'rect') {
        const { x, y, width: w, height: h } = m
        const corners: [number, number][] = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]]
        return Math.max(0, Math.min(...corners.map((c, i) => toSegment(q, c, corners[(i + 1) % 4]!))) - half)
      }
      const rx = Math.max(m.width / 2, 0.01)
      const ry = Math.max(m.height / 2, 0.01)
      const nx = (q[0] - (m.x + rx)) / rx
      const ny = (q[1] - (m.y + ry)) / ry
      return Math.max(0, Math.abs(Math.hypot(nx, ny) - 1) * Math.min(rx, ry) - half)
    }
    default:
      return toBox(m, p)
  }
}

/** The mark moved by (dx, dy). */
export function moved(m: PdfMark, dx: number, dy: number): PdfMark {
  switch (m.kind) {
    case 'line':
      return { ...m, x1: m.x1 + dx, y1: m.y1 + dy, x2: m.x2 + dx, y2: m.y2 + dy }
    case 'ink':
      return { ...m, strokes: m.strokes.map((s) => s.map(([x, y]) => [x + dx, y + dy] as [number, number])) }
    default:
      return { ...m, x: m.x + dx, y: m.y + dy }
  }
}

/** The point a mark turns about: a text's anchor, the middle of anything else. */
function pivotOf(m: PdfMark): [number, number] {
  if (m.kind === 'text') return [m.x, m.y]
  const b = bounds(m)
  return [b.x + b.width / 2, b.y + b.height / 2]
}

/**
 * The selection frame as a free-transform box (the Editor's Ctrl+T maths):
 * the mark's unturned box, grown by `pad`, and its turn about its pivot.
 * Lines and drawings have no turn of their own; theirs is always upright.
 */
export function frameOf(m: PdfMark, pad = 0): TransformState {
  const b = bounds(m)
  const box = { x: b.x - pad, y: b.y - pad, width: b.width + pad * 2, height: b.height + pad * 2 }
  const deg = 'rotation' in m ? m.rotation : 0
  if (!deg) return { box, m: { a: 1, b: 0, c: 0, d: 1, e: 0, f: 0 } }
  const r = (deg * Math.PI) / 180
  const cos = Math.cos(r)
  const sin = Math.sin(r)
  const [px, py] = pivotOf(m)
  return { box, m: { a: cos, b: sin, c: -sin, d: cos, e: px - cos * px + sin * py, f: py - sin * px - cos * py } }
}

/** Degrees into (-180, 180]. */
function degrees(rad: number): number {
  let d = (rad * 180) / Math.PI
  d = ((d % 360) + 360) % 360
  return d > 180 ? d - 360 : d
}

/**
 * The mark carried by `t`, which maps its unturned space onto the page (what
 * dragging its frame gives): `turn` for the turning ring, else a move or a
 * scale along the frame's own sides. Lines and drawings take it point by
 * point; boxes keep their turn and take the new size; text scales evenly.
 */
export function transformed(m: PdfMark, t: Affine, turn: boolean): PdfMark {
  const at = (x: number, y: number): [number, number] => {
    const q = apply(t, { x, y })
    return [q.x, q.y]
  }
  if (m.kind === 'line') {
    const [x1, y1] = at(m.x1, m.y1)
    const [x2, y2] = at(m.x2, m.y2)
    return { ...m, x1, y1, x2, y2 }
  }
  if (m.kind === 'ink') return { ...m, strokes: m.strokes.map((s) => s.map(([x, y]) => at(x, y))) }
  // Scale along the mark's own sides: t with its turn taken back out.
  const r = (m.rotation * Math.PI) / 180
  const sx = turn ? 1 : Math.abs(Math.cos(r) * t.a + Math.sin(r) * t.b)
  const sy = turn ? 1 : Math.abs(-Math.sin(r) * t.c + Math.cos(r) * t.d)
  const rotation = turn ? degrees(Math.atan2(t.b, t.a)) : m.rotation
  if (m.kind === 'text') {
    const [x, y] = at(m.x, m.y)
    return { ...m, x, y, size: Math.max(1, m.size * sx), rotation }
  }
  const b = bounds(m)
  const [cx, cy] = at(b.x + b.width / 2, b.y + b.height / 2)
  const width = Math.max(0.5, b.width * sx)
  const height = Math.max(0.5, b.height * sy)
  return { ...m, x: cx - width / 2, y: cy - height / 2, width, height, rotation }
}

/** Strokes drawn in a unit box (signature pad) placed into a box on the page. */
export function placeStrokes(
  strokes: [number, number][][],
  x: number,
  y: number,
  width: number,
  height: number,
): [number, number][][] {
  return strokes.map((s) => s.map(([u, v]) => [x + u * width, y + v * height] as [number, number]))
}

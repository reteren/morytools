// Hand edits on a Repix sprite, painted live on the canvas. Mirror of
// crates/mory-tools/src/repix/edit.rs: the same list goes to Rust, which makes
// the file that is saved, so the fill rule must stay identical.

import type { RepixEdit, RepixRect } from '../../lib/types'

export type Rgb = [number, number, number]

/** Black to white, the 100 % of the fill tolerance. */
const MAX_DISTANCE = 441.673

export function applyEdits(img: ImageData, edits: RepixEdit[]): void {
  for (const edit of edits) applyEdit(img, edit)
}

export function applyEdit(img: ImageData, edit: RepixEdit): void {
  switch (edit.kind) {
    case 'pixels':
      for (const [x, y] of edit.pixels) setPixel(img, x, y, edit.color)
      break
    case 'fill':
      fill(img, edit.x, edit.y, edit.color, edit.tolerance, edit.global, edit.selection)
      break
    case 'clear': {
      const r = clip(img, edit.rect)
      if (!r) break
      for (let y = r[1]; y <= r[3]; y++) for (let x = r[0]; x <= r[2]; x++) setPixel(img, x, y, null)
      break
    }
  }
}

export function setPixel(img: ImageData, x: number, y: number, color: Rgb | null): void {
  if (x < 0 || y < 0 || x >= img.width || y >= img.height) return
  const i = (y * img.width + x) * 4
  const d = img.data
  if (color) {
    d[i] = color[0]
    d[i + 1] = color[1]
    d[i + 2] = color[2]
    d[i + 3] = 255
  } else {
    d[i] = d[i + 1] = d[i + 2] = d[i + 3] = 0
  }
}

/** RGBA at (x, y). */
export function pixelAt(img: ImageData, x: number, y: number): [number, number, number, number] {
  const i = (y * img.width + x) * 4
  const d = img.data
  return [d[i]!, d[i + 1]!, d[i + 2]!, d[i + 3]!]
}

/** The selection clipped to the picture, or the whole picture. */
function clip(img: ImageData, rect: RepixRect | null): RepixRect | null {
  if (img.width === 0 || img.height === 0) return null
  const [x0, y0, x1, y1] = rect ?? [0, 0, img.width - 1, img.height - 1]
  const cx1 = Math.min(x1, img.width - 1)
  const cy1 = Math.min(y1, img.height - 1)
  return x0 <= cx1 && y0 <= cy1 ? [x0, y0, cx1, cy1] : null
}

function fill(
  img: ImageData,
  sx: number,
  sy: number,
  color: Rgb,
  tolerance: number,
  global: boolean,
  selection: RepixRect | null,
): void {
  const box = clip(img, selection)
  if (!box) return
  const [bx0, by0, bx1, by1] = box
  if (sx < bx0 || sx > bx1 || sy < by0 || sy > by1) return
  const seed = pixelAt(img, sx, sy)
  if (seed[0] === color[0] && seed[1] === color[1] && seed[2] === color[2] && seed[3] === 255) return
  const tol = (Math.min(tolerance, 100) / 100) * MAX_DISTANCE
  const d = img.data
  const matches = (i: number) => {
    if ((d[i + 3] === 0) !== (seed[3] === 0)) return false
    if (seed[3] === 0) return true
    const dr = d[i]! - seed[0]
    const dg = d[i + 1]! - seed[1]
    const db = d[i + 2]! - seed[2]
    return Math.sqrt(dr * dr + dg * dg + db * db) <= tol
  }
  const w = img.width
  const paint = (x: number, y: number) => setPixel(img, x, y, color)
  if (global) {
    for (let y = by0; y <= by1; y++) for (let x = bx0; x <= bx1; x++) if (matches((y * w + x) * 4)) paint(x, y)
    return
  }
  const seen = new Uint8Array(w * img.height)
  const queue: number[] = [sy * w + sx]
  seen[sy * w + sx] = 1
  for (let head = 0; head < queue.length; head++) {
    const p = queue[head]!
    const x = p % w
    const y = (p - x) / w
    if (!matches(p * 4)) continue
    paint(x, y)
    const visit = (n: number) => {
      if (!seen[n]) {
        seen[n] = 1
        queue.push(n)
      }
    }
    if (x > bx0) visit(p - 1)
    if (x < bx1) visit(p + 1)
    if (y > by0) visit(p - w)
    if (y < by1) visit(p + w)
  }
}

/** Pixels from `a` to `b`, so a fast mouse leaves no gaps. */
export function line(a: [number, number], b: [number, number]): [number, number][] {
  const dx = b[0] - a[0]
  const dy = b[1] - a[1]
  const steps = Math.max(Math.abs(dx), Math.abs(dy), 1)
  const out: [number, number][] = []
  for (let i = 0; i <= steps; i++) out.push([a[0] + Math.trunc((dx * i) / steps), a[1] + Math.trunc((dy * i) / steps)])
  return out
}

/**
 * Up to `count` clearly different colours of the picture, the most used kinds
 * first. Colours are ranked by how much of the picture their neighbourhood
 * covers (16 levels per channel), each neighbourhood is shown by its most
 * used real colour, and one too close to a colour already taken is skipped —
 * so a photo-like picture gives its reds, creams and greens instead of
 * fourteen shades of its biggest area. A tight palette (Limit colors) keeps
 * every colour.
 */
export function topColors(img: ImageData, count: number): Rgb[] {
  const d = img.data
  const exact = new Map<number, number>()
  for (let i = 0; i < d.length; i += 4) {
    if (d[i + 3] !== 255) continue
    const key = (d[i]! << 16) | (d[i + 1]! << 8) | d[i + 2]!
    exact.set(key, (exact.get(key) ?? 0) + 1)
  }
  const groups = new Map<number, { total: number; best: number; bestCount: number }>()
  for (const [key, n] of exact) {
    const g = ((key >> 20) & 0xf) << 8 | ((key >> 12) & 0xf) << 4 | ((key >> 4) & 0xf)
    const group = groups.get(g)
    if (!group) groups.set(g, { total: n, best: key, bestCount: n })
    else {
      group.total += n
      if (n > group.bestCount) {
        group.best = key
        group.bestCount = n
      }
    }
  }
  const ranked: Rgb[] = [...groups.values()]
    .sort((a, b) => b.total - a.total)
    .map(({ best: k }) => [(k >> 16) & 255, (k >> 8) & 255, k & 255])
  const picked: Rgb[] = []
  // Loosen the spacing until the row is full or every colour is in.
  for (let spacing = 64; picked.length < count && spacing >= 1; spacing /= 2) {
    for (const c of ranked) {
      if (picked.length >= count) break
      if (picked.some((p) => distance(p, c) < spacing)) continue
      picked.push(c)
    }
  }
  return picked
}

/** "Redmean" colour distance: cheap and close enough to how far apart colours look. */
function distance(a: Rgb, b: Rgb): number {
  const r = (a[0] + b[0]) / 2
  const dr = a[0] - b[0]
  const dg = a[1] - b[1]
  const db = a[2] - b[2]
  return Math.sqrt((2 + r / 256) * dr * dr + 4 * dg * dg + (2 + (255 - r) / 256) * db * db)
}

export function toHex([r, g, b]: Rgb): string {
  return '#' + [r, g, b].map((v) => v.toString(16).padStart(2, '0')).join('')
}

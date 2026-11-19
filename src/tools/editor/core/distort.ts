// Drawing a picture into a free quad (Ctrl + a transform handle, Photoshop's
// Distort; author, 3.0.7). The live view cuts the picture into a grid of
// triangles, each one an affine drawImage the canvas does on the GPU; the
// applied result is the exact perspective, sampled pixel by pixel.

import type { Rect } from './mask'
import { invertHomography, project, squareToQuad, type Quad } from './transform'

const GRID = 16

/**
 * Draws `source` (its pixel (0, 0) at `box.x, box.y` in the document) onto
 * `ctx` so that the box lands on `quad`; `ox, oy` is where the document's
 * origin is in `ctx`. Fast and close: for the view while dragging.
 */
export function drawWarped(ctx: CanvasRenderingContext2D, source: CanvasImageSource, box: Rect, quad: Quad, ox = 0, oy = 0): void {
  const H = squareToQuad(quad)
  const pts: { x: number; y: number }[] = []
  for (let j = 0; j <= GRID; j++) for (let i = 0; i <= GRID; i++) pts.push(project(H, i / GRID, j / GRID))
  const sw = box.width / GRID
  const sh = box.height / GRID
  ctx.save()
  ctx.imageSmoothingQuality = 'high'
  for (let j = 0; j < GRID; j++) {
    for (let i = 0; i < GRID; i++) {
      const p00 = pts[j * (GRID + 1) + i]!
      const p10 = pts[j * (GRID + 1) + i + 1]!
      const p01 = pts[(j + 1) * (GRID + 1) + i]!
      const p11 = pts[(j + 1) * (GRID + 1) + i + 1]!
      const u0 = i * sw
      const v0 = j * sh
      // Two triangles a cell, each mapped by its own affine transform.
      triangle(ctx, source, [u0, v0, u0 + sw, v0, u0, v0 + sh], [p00, p10, p01], ox, oy)
      triangle(ctx, source, [u0 + sw, v0, u0 + sw, v0 + sh, u0, v0 + sh], [p10, p11, p01], ox, oy)
    }
  }
  ctx.restore()
}

function triangle(
  ctx: CanvasRenderingContext2D,
  source: CanvasImageSource,
  s: number[],
  d: { x: number; y: number }[],
  ox: number,
  oy: number,
): void {
  const [s0x, s0y, s1x, s1y, s2x, s2y] = s as [number, number, number, number, number, number]
  const [d0, d1, d2] = d as [{ x: number; y: number }, { x: number; y: number }, { x: number; y: number }]
  const den = (s1x - s0x) * (s2y - s0y) - (s2x - s0x) * (s1y - s0y)
  if (Math.abs(den) < 1e-9) return
  // Affine (a c e / b d f) taking the source triangle onto the target one.
  const a = ((d1.x - d0.x) * (s2y - s0y) - (d2.x - d0.x) * (s1y - s0y)) / den
  const c = ((d2.x - d0.x) * (s1x - s0x) - (d1.x - d0.x) * (s2x - s0x)) / den
  const b = ((d1.y - d0.y) * (s2y - s0y) - (d2.y - d0.y) * (s1y - s0y)) / den
  const dd = ((d2.y - d0.y) * (s1x - s0x) - (d1.y - d0.y) * (s2x - s0x)) / den
  const e = d0.x - a * s0x - c * s0y
  const f = d0.y - b * s0x - dd * s0y
  // The clip is grown half a pixel round its middle: neighbours overlap and no seam shows.
  const mx = (d0.x + d1.x + d2.x) / 3
  const my = (d0.y + d1.y + d2.y) / 3
  const grow = (p: { x: number; y: number }) => {
    const vx = p.x - mx
    const vy = p.y - my
    const l = Math.hypot(vx, vy) || 1
    return { x: p.x + (vx / l) * 0.6 + ox, y: p.y + (vy / l) * 0.6 + oy }
  }
  const g0 = grow(d0)
  const g1 = grow(d1)
  const g2 = grow(d2)
  ctx.save()
  ctx.beginPath()
  ctx.moveTo(g0.x, g0.y)
  ctx.lineTo(g1.x, g1.y)
  ctx.lineTo(g2.x, g2.y)
  ctx.closePath()
  ctx.clip()
  ctx.setTransform(a, b, c, dd, e + ox, f + oy)
  ctx.drawImage(source, 0, 0)
  ctx.restore()
}

/**
 * The exact perspective of `source` into `rect` (document pixels): every
 * pixel samples the source bilinearly through the inverse map. Null when the
 * quad folds flat.
 */
export function warpExact(source: HTMLCanvasElement, box: Rect, quad: Quad, rect: Rect): ImageData | null {
  const inv = invertHomography(squareToQuad(quad))
  if (!inv || rect.width <= 0 || rect.height <= 0) return null
  const sw = source.width
  const shh = source.height
  const src = source.getContext('2d', { willReadFrequently: true })!.getImageData(0, 0, sw, shh).data
  const out = new ImageData(rect.width, rect.height)
  const o = out.data
  for (let y = 0; y < rect.height; y++) {
    const py = rect.y + y + 0.5
    for (let x = 0; x < rect.width; x++) {
      const px = rect.x + x + 0.5
      const w = inv.g * px + inv.h * py + 1
      if (w <= 0) continue
      const u = (inv.a * px + inv.b * py + inv.c) / w
      const v = (inv.d * px + inv.e * py + inv.f) / w
      if (u < 0 || v < 0 || u > 1 || v > 1) continue
      // Source pixel centres sit at .5.
      const sx = u * box.width - 0.5
      const sy = v * box.height - 0.5
      const x0 = Math.floor(sx)
      const y0 = Math.floor(sy)
      const fx = sx - x0
      const fy = sy - y0
      let r = 0
      let g = 0
      let b = 0
      let a = 0
      for (let k = 0; k < 4; k++) {
        const xx = x0 + (k & 1)
        const yy = y0 + (k >> 1)
        if (xx < 0 || yy < 0 || xx >= sw || yy >= shh) continue
        const wgt = (k & 1 ? fx : 1 - fx) * (k >> 1 ? fy : 1 - fy)
        const i = (yy * sw + xx) * 4
        const al = src[i + 3]! * wgt
        // Premultiplied, so transparent edges do not bleed dark.
        r += src[i]! * al
        g += src[i + 1]! * al
        b += src[i + 2]! * al
        a += al
      }
      if (a <= 0) continue
      const n = (y * rect.width + x) * 4
      o[n] = r / a
      o[n + 1] = g / a
      o[n + 2] = b / a
      o[n + 3] = a
    }
  }
  return out
}

/** `warpExact` as a canvas placed at `rect`, ready to drawImage. */
export function warpCanvas(source: HTMLCanvasElement, box: Rect, quad: Quad, rect: Rect): HTMLCanvasElement | null {
  const data = warpExact(source, box, quad, rect)
  if (!data) return null
  const c = document.createElement('canvas')
  c.width = rect.width
  c.height = rect.height
  c.getContext('2d')!.putImageData(data, 0, 0)
  return c
}

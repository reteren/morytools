// Brush, pencil and eraser strokes.
//
// A stroke is painted at full strength into a document-sized buffer (dabs
// along the pointer path, `flow` per dab), and the buffer is laid onto the
// layer once with the stroke's opacity when the button is released. That is
// how Photoshop keeps a stroke from darkening where it crosses itself: the
// opacity caps the stroke, the flow builds it up. The eraser lays the same
// buffer with `destination-out`. A selection clips the buffer.

import { ctx2d, newCanvas, type Layer } from './doc.svelte'

export type StrokeKind = 'brush' | 'pencil' | 'eraser'

export interface BrushOptions {
  /** Diameter, document pixels. */
  size: number
  /** 0..1: soft edge → hard edge. */
  hardness: number
  /** 0..1, caps the whole stroke. */
  opacity: number
  /** 0..1, per dab. */
  flow: number
  /** Distance between dabs as a fraction of the size. */
  spacing: number
  /** Pen pressure scales the size. */
  pressureSize: boolean
  /** Eraser: hard pixel edges like the pencil. */
  hardEraser: boolean
}

export const DEFAULT_BRUSH: BrushOptions = {
  size: 24,
  hardness: 0.8,
  opacity: 1,
  flow: 1,
  spacing: 0.12,
  pressureSize: true,
  hardEraser: false,
}

type Rgb = [number, number, number]

/** A round dab of `size` px, colored, soft by `hardness`; aliased for the pencil. */
function makeTip(size: number, hardness: number, color: Rgb, aliased: boolean): HTMLCanvasElement {
  const d = Math.max(1, Math.ceil(size))
  const c = newCanvas(d, d)
  const g = ctx2d(c)
  const [r, gr, b] = color
  if (aliased) {
    const img = g.createImageData(d, d)
    const rad = size / 2
    for (let y = 0; y < d; y++) {
      for (let x = 0; x < d; x++) {
        const dx = x + 0.5 - d / 2
        const dy = y + 0.5 - d / 2
        if (dx * dx + dy * dy <= rad * rad || d <= 2) {
          const i = (y * d + x) * 4
          img.data[i] = r
          img.data[i + 1] = gr
          img.data[i + 2] = b
          img.data[i + 3] = 255
        }
      }
    }
    g.putImageData(img, 0, 0)
    return c
  }
  const rad = size / 2
  const grad = g.createRadialGradient(d / 2, d / 2, 0, d / 2, d / 2, rad)
  const h = Math.min(0.99, Math.max(0, hardness))
  grad.addColorStop(0, `rgba(${r},${gr},${b},1)`)
  grad.addColorStop(h, `rgba(${r},${gr},${b},1)`)
  // A smooth falloff, not a linear ramp: soft brushes look airbrushed.
  for (let i = 1; i <= 4; i++) {
    const t = i / 4
    const a = Math.pow(1 - t, 2)
    grad.addColorStop(h + (1 - h) * t, `rgba(${r},${gr},${b},${a})`)
  }
  g.fillStyle = grad
  g.beginPath()
  g.arc(d / 2, d / 2, rad, 0, Math.PI * 2)
  g.fill()
  return c
}

export interface StrokePoint {
  x: number
  y: number
  pressure: number
}

export class Stroke {
  readonly kind: StrokeKind
  readonly layer: Layer
  readonly opts: BrushOptions
  /** Document-sized; dabs at full stroke strength. */
  readonly buffer: HTMLCanvasElement
  private readonly g: CanvasRenderingContext2D
  private readonly aliased: boolean
  private readonly color: Rgb
  private tips = new Map<number, HTMLCanvasElement>()
  /** The buffer clipped by the selection, reused between frames. */
  private clipped: HTMLCanvasElement | null = null
  private last: StrokePoint | null = null
  /** Distance walked since the last dab. */
  private carry = 0
  /** Dirty box in document pixels. */
  minX = Infinity
  minY = Infinity
  maxX = -Infinity
  maxY = -Infinity

  constructor(kind: StrokeKind, layer: Layer, opts: BrushOptions, color: Rgb, docWidth: number, docHeight: number) {
    this.kind = kind
    this.layer = layer
    this.opts = { ...opts }
    this.color = kind === 'eraser' ? [0, 0, 0] : color
    this.aliased = kind === 'pencil' || (kind === 'eraser' && opts.hardEraser)
    this.buffer = newCanvas(docWidth, docHeight)
    this.g = ctx2d(this.buffer)
    this.g.imageSmoothingEnabled = !this.aliased
  }

  private tip(size: number): HTMLCanvasElement {
    // Sizes are bucketed so a pressure stroke reuses a handful of tips.
    const key = size < 8 ? Math.round(size * 4) / 4 : Math.round(size)
    let t = this.tips.get(key)
    if (!t) {
      t = makeTip(key, this.aliased ? 1 : this.opts.hardness, this.color, this.aliased)
      this.tips.set(key, t)
    }
    return t
  }

  private dab(p: StrokePoint): void {
    const pressure = this.opts.pressureSize ? p.pressure : 1
    const size = Math.max(1, this.opts.size * pressure)
    const t = this.tip(size)
    let x = p.x - t.width / 2
    let y = p.y - t.height / 2
    if (this.aliased) {
      x = Math.round(x)
      y = Math.round(y)
    }
    this.g.globalAlpha = this.opts.flow
    this.g.drawImage(t, x, y)
    this.minX = Math.min(this.minX, x)
    this.minY = Math.min(this.minY, y)
    this.maxX = Math.max(this.maxX, x + t.width)
    this.maxY = Math.max(this.maxY, y + t.height)
  }

  /** Adds a pointer position; dabs every `spacing × size` along the way. */
  to(p: StrokePoint): void {
    const last = this.last
    if (!last) {
      this.dab(p)
      this.last = p
      return
    }
    const dx = p.x - last.x
    const dy = p.y - last.y
    const dist = Math.hypot(dx, dy)
    const step = Math.max(this.aliased ? 0.5 : 0.75, this.opts.size * this.opts.spacing)
    let walked = step - this.carry
    while (walked <= dist) {
      const t = walked / dist
      this.dab({ x: last.x + dx * t, y: last.y + dy * t, pressure: last.pressure + (p.pressure - last.pressure) * t })
      walked += step
    }
    this.carry = dist - (walked - step)
    this.last = p
  }

  /** Laid onto `target` (a copy of the layer while previewing, the layer at the end). */
  apply(target: CanvasRenderingContext2D, targetX: number, targetY: number, clip: HTMLCanvasElement | null): void {
    let src: HTMLCanvasElement = this.buffer
    if (clip) {
      this.clipped ??= newCanvas(this.buffer.width, this.buffer.height)
      src = this.clipped
      const g = ctx2d(src)
      g.globalCompositeOperation = 'copy'
      g.drawImage(this.buffer, 0, 0)
      g.globalCompositeOperation = 'destination-in'
      g.drawImage(clip, 0, 0)
    }
    target.save()
    target.globalAlpha = this.opts.opacity
    target.globalCompositeOperation = this.kind === 'eraser' ? 'destination-out' : 'source-over'
    target.drawImage(src, -targetX, -targetY)
    target.restore()
  }

  /** Document rect the stroke touched, or null if nothing was painted. */
  dirty(): { x: number; y: number; width: number; height: number } | null {
    if (this.maxX < this.minX) return null
    const x = Math.floor(this.minX)
    const y = Math.floor(this.minY)
    return { x, y, width: Math.ceil(this.maxX) - x, height: Math.ceil(this.maxY) - y }
  }
}

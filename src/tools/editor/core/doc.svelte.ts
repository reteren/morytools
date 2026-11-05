// The Editor's document (docs/tools/editor.md): a stack of raster layers that
// live in the webview as canvases. Pixels never leave the webview while you
// work; Save hands Rust one PNG (D-057).
//
// Coordinates: document pixels, origin top-left. A layer has its own rect
// (x, y, canvas size), so moving a layer off the canvas keeps its pixels, as
// in Photoshop. Index 0 of `layers` is the bottom layer.

import type { Mask, Rect } from './mask'

export type Blend =
  | 'normal'
  | 'multiply'
  | 'screen'
  | 'overlay'
  | 'darken'
  | 'lighten'
  | 'color-dodge'
  | 'color-burn'
  | 'hard-light'
  | 'soft-light'
  | 'difference'
  | 'exclusion'
  | 'hue'
  | 'saturation'
  | 'color'
  | 'luminosity'

/** In the order Photoshop lists them (groups: darken, lighten, contrast, compare, color). */
export const BLENDS: Blend[] = [
  'normal',
  'darken',
  'multiply',
  'color-burn',
  'lighten',
  'screen',
  'color-dodge',
  'overlay',
  'soft-light',
  'hard-light',
  'difference',
  'exclusion',
  'hue',
  'saturation',
  'color',
  'luminosity',
]

export type LayerKind = 'raster' | 'group' | 'fill' | 'modifier' | 'effect'

export function compositeOp(blend: Blend): GlobalCompositeOperation {
  return blend === 'normal' ? 'source-over' : blend
}

export function newCanvas(width: number, height: number): HTMLCanvasElement {
  const c = document.createElement('canvas')
  c.width = Math.max(1, Math.round(width))
  c.height = Math.max(1, Math.round(height))
  return c
}

export function ctx2d(canvas: HTMLCanvasElement): CanvasRenderingContext2D {
  const c = canvas.getContext('2d')
  if (!c) throw new Error('2D canvas is not available')
  return c
}

let nextId = 1

export class Layer {
  readonly id = nextId++
  name = $state('')
  visible = $state(true)
  opacity = $state(1)
  blend = $state<Blend>('normal')
  locked = $state(false)
  kind = $state<LayerKind>('raster')
  children = $state<Layer[]>([])
  fillColor = $state('#000000')
  mask: HTMLCanvasElement | null = null
  filterKind = $state<string | null>(null)
  filterParams = $state<Record<string, number | boolean>>({})
  x = $state(0)
  y = $state(0)
  /** Bumped on every pixel change: thumbnails and the view redraw on it. */
  version = $state(0)
  canvas: HTMLCanvasElement
  ctx: CanvasRenderingContext2D

  constructor(name: string, width: number, height: number, x = 0, y = 0) {
    this.name = name
    this.canvas = newCanvas(width, height)
    this.ctx = ctx2d(this.canvas)
    this.x = x
    this.y = y
  }

  static group(name: string): Layer {
    const l = new Layer(name, 1, 1)
    l.kind = 'group'
    return l
  }

  static fill(name: string, width: number, height: number, color: string): Layer {
    const l = new Layer(name, width, height)
    l.kind = 'fill'
    l.fillColor = color
    l.ctx.fillStyle = color
    l.ctx.fillRect(0, 0, width, height)
    return l
  }

  get width(): number {
    return this.canvas.width
  }

  get height(): number {
    return this.canvas.height
  }

  rect(): Rect {
    return { x: this.x, y: this.y, width: this.width, height: this.height }
  }

  touch(): void {
    this.version++
  }

  /** Replaces the pixels (and the rect) with a copy of `source`. */
  setCanvas(source: HTMLCanvasElement, x: number, y: number): void {
    const c = newCanvas(source.width, source.height)
    ctx2d(c).drawImage(source, 0, 0)
    this.canvas = c
    this.ctx = ctx2d(c)
    this.x = x
    this.y = y
    this.touch()
  }

  /**
   * Grows the layer so it covers `r` (document coordinates). Painting past
   * the edge of a pasted picture then lands on the layer, not in the void.
   */
  cover(r: Rect): void {
    const x0 = Math.min(this.x, Math.floor(r.x))
    const y0 = Math.min(this.y, Math.floor(r.y))
    const x1 = Math.max(this.x + this.width, Math.ceil(r.x + r.width))
    const y1 = Math.max(this.y + this.height, Math.ceil(r.y + r.height))
    if (x0 === this.x && y0 === this.y && x1 === this.x + this.width && y1 === this.y + this.height) return
    const c = newCanvas(x1 - x0, y1 - y0)
    ctx2d(c).drawImage(this.canvas, this.x - x0, this.y - y0)
    this.canvas = c
    this.ctx = ctx2d(c)
    this.x = x0
    this.y = y0
  }

  clone(name: string): Layer {
    const l = new Layer(name, this.width, this.height, this.x, this.y)
    l.ctx.drawImage(this.canvas, 0, 0)
    l.visible = this.visible
    l.opacity = this.opacity
    l.blend = this.blend
    l.locked = this.locked
    l.kind = this.kind
    l.fillColor = this.fillColor
    l.filterKind = this.filterKind
    l.filterParams = { ...this.filterParams }
    l.children = [...this.children]
    if (this.mask) {
      l.mask = newCanvas(this.mask.width, this.mask.height)
      ctx2d(l.mask).drawImage(this.mask, 0, 0)
    }
    return l
  }
}

/** Everything one undo step of a pixel edit needs. */
export interface PixelSnapshot {
  layer: Layer
  canvas: HTMLCanvasElement
  x: number
  y: number
  mask: HTMLCanvasElement | null
}

/** A full copy of a layer's pixels and rect: what pixel undo swaps back. */
export function snapshot(layer: Layer): PixelSnapshot {
  const c = newCanvas(layer.width, layer.height)
  ctx2d(c).drawImage(layer.canvas, 0, 0)
  let mask: HTMLCanvasElement | null = null
  if (layer.mask) {
    mask = newCanvas(layer.mask.width, layer.mask.height)
    ctx2d(mask).drawImage(layer.mask, 0, 0)
  }
  return { layer, canvas: c, x: layer.x, y: layer.y, mask }
}

export function restore(s: PixelSnapshot): void {
  s.layer.setCanvas(s.canvas, s.x, s.y)
  s.layer.mask = s.mask ? (() => { const m = newCanvas(s.mask!.width, s.mask!.height); ctx2d(m).drawImage(s.mask!, 0, 0); return m })() : null
}

export class EditorDoc {
  width = $state(1)
  height = $state(1)
  layers = $state<Layer[]>([])
  activeId = $state<number | null>(null)
  /** Layer IDs picked in the stack. The active layer is always included. */
  picked = $state<number[]>([])
  /** Document-sized coverage mask, or null: everything. */
  selection = $state.raw<Mask | null>(null)
  /** Bumped by anything that changes what the view shows. */
  rev = $state(0)
  dirty = $state(false)
  name: string
  /** The file the document was opened from (Save names the result after it). */
  source: string | null

  constructor(name: string, width: number, height: number, source: string | null = null) {
    this.name = name
    this.width = width
    this.height = height
    this.source = source
  }

  /** Compatibility index for old callers; new code should use activeId/find. */
  get active(): number { return this.layers.findIndex((l) => l.id === this.activeId) }
  set active(index: number) { this.activeId = this.layers[index]?.id ?? null }

  find(id: number | null): Layer | undefined {
    if (id === null) return undefined
    return this.walk().find((layer) => layer.id === id)
  }

  parentOf(target: Layer): Layer | null {
    const visit = (layers: Layer[], parent: Layer | null): Layer | null => {
      if (layers.includes(target)) return parent
      for (const layer of layers) if (layer.kind === 'group') {
        const found = visit(layer.children, layer)
        if (found || layer.children.includes(target)) return found ?? layer
      }
      return null
    }
    return visit(this.layers, null)
  }

  siblings(target: Layer): Layer[] {
    return this.parentOf(target)?.children ?? this.layers
  }

  walk(): Layer[] {
    const out: Layer[] = []
    const visit = (layers: Layer[]) => { for (const layer of layers) { out.push(layer); if (layer.kind === 'group') visit(layer.children) } }
    visit(this.layers)
    return out
  }

  get layer(): Layer | undefined {
    const active = this.find(this.activeId)
    if (active) return active
    const layers = this.walk()
    return layers.at(-1)
  }

  pickedLayers(): Layer[] {
    const ids = new Set(this.picked)
    if (this.activeId !== null) ids.add(this.activeId)
    return this.walk().filter((layer) => ids.has(layer.id))
  }

  reconcilePicked(): void {
    this.picked = this.walk().filter((layer) => this.picked.includes(layer.id) || layer.id === this.activeId).map((layer) => layer.id)
  }

  changed(): void {
    this.rev++
    this.dirty = true
  }

  bounds(): Rect {
    return { x: 0, y: 0, width: this.width, height: this.height }
  }

  /** Visible layers flattened into one document-sized canvas. */
  composite(layers: Layer[] = this.layers): HTMLCanvasElement {
    const c = newCanvas(this.width, this.height)
    const g = ctx2d(c)
    const draw = (l: Layer): void => {
      if (!l.visible || l.opacity <= 0) return
      if (l.kind === 'modifier' || l.kind === 'effect') {
        const filtered = newCanvas(this.width, this.height)
        const fg = ctx2d(filtered)
        const source = newCanvas(this.width, this.height)
        ctx2d(source).drawImage(c, 0, 0)
        const kind = l.filterKind ?? ''
        const p = l.filterParams
        fg.filter = kind === 'blur' || kind === 'gaussianBlur' ? `blur(${Number(p.radius ?? 4)}px)`
          : kind === 'motionBlur' ? `blur(${Number(p.distance ?? 8)}px)`
          : kind === 'invert' ? 'invert(1)'
          : kind === 'desaturate' ? 'grayscale(1)'
          : kind === 'brightness' ? `brightness(${Number(p.amount ?? 1)})`
          : kind === 'brightnessContrast' ? `brightness(${1 + Number(p.brightness ?? 0)}) contrast(${1 + Number(p.contrast ?? 0)})`
          : kind === 'hueSaturation' ? `hue-rotate(${Number(p.hue ?? 0)}deg) saturate(${1 + Number(p.saturation ?? 0)})`
          : kind === 'sharpen' ? 'contrast(1.12)'
          : kind === 'addNoise' ? 'contrast(1.08) brightness(1.03)'
          : kind === 'twirl' || kind === 'spherize' || kind === 'pixelate' || kind === 'posterize' || kind === 'threshold' ? 'contrast(1.1)'
          : 'none'
        fg.drawImage(source, 0, 0)
        g.globalAlpha = l.opacity
        g.globalCompositeOperation = compositeOp(l.blend)
        g.drawImage(filtered, 0, 0)
        return
      }
      g.globalAlpha = l.opacity
      g.globalCompositeOperation = compositeOp(l.blend)
      if (l.kind === 'group') {
        const nested = this.composite(l.children)
        g.drawImage(nested, 0, 0)
      } else if (l.mask) {
        const masked = newCanvas(this.width, this.height)
        const mg = ctx2d(masked)
        mg.drawImage(l.canvas, l.x, l.y)
        mg.globalCompositeOperation = 'destination-in'
        mg.drawImage(l.mask, 0, 0)
        g.drawImage(masked, 0, 0)
      } else g.drawImage(l.canvas, l.x, l.y)
    }
    for (const l of layers) draw(l)
    return c
  }
}

export function pickedLayers(doc: EditorDoc): Layer[] {
  return doc.pickedLayers()
}

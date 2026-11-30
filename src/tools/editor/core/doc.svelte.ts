// The Editor's document (docs/tools/editor.md): a stack of raster layers that
// live in the webview as canvases. Pixels never leave the webview while you
// work; Save hands Rust one PNG (D-057).
//
// Coordinates: document pixels, origin top-left. A layer has its own rect
// (x, y, canvas size), so moving a layer off the canvas keeps its pixels, as
// in Photoshop. Index 0 of `layers` is the bottom layer.

import type { ColorSpace } from '../../../lib/types'
import type { Mask, Rect } from './mask'
import { composite as compositeLayers } from './composite'
import type { GradientValue } from './gradient'
import type { SmartPlacement } from './smart'
import type { TextPlacement } from './textplace'
import { cloneStyle, DEFAULT_LIGHT, type GlobalLight, type LayerStyle } from './layerstyle'

/** Modes the 2D canvas draws itself (its globalCompositeOperation names). */
export type NativeBlend =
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

/** Photoshop's modes the canvas lacks: computed per pixel in blend.ts. */
export type CustomBlend =
  | 'dissolve'
  | 'linear-burn'
  | 'darker-color'
  | 'linear-dodge'
  | 'lighter-color'
  | 'vivid-light'
  | 'linear-light'
  | 'pin-light'
  | 'hard-mix'
  | 'subtract'
  | 'divide'

export type Blend = NativeBlend | CustomBlend

/** In the order Photoshop lists them, in its groups (normal, darken, lighten, contrast, compare, color). */
export const BLEND_GROUPS: Blend[][] = [
  ['normal', 'dissolve'],
  ['darken', 'multiply', 'color-burn', 'linear-burn', 'darker-color'],
  ['lighten', 'screen', 'color-dodge', 'linear-dodge', 'lighter-color'],
  ['overlay', 'soft-light', 'hard-light', 'vivid-light', 'linear-light', 'pin-light', 'hard-mix'],
  ['difference', 'exclusion', 'subtract', 'divide'],
  ['hue', 'saturation', 'color', 'luminosity'],
]

export const BLENDS: Blend[] = BLEND_GROUPS.flat()

export type LayerKind = 'raster' | 'group' | 'fill' | 'gradient' | 'gradientMap' | 'modifier' | 'effect' | 'smart' | 'text'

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
  filterParams = $state<Record<string, number | boolean | string>>({})
  gradientValue = $state<GradientValue | null>(null)
  /**
   * A baked filter (author, 2026-11-05: "запечённый фильтр"): an effect,
   * modifier or gradient map whose settings are frozen. It still filters what
   * is below, but only where its own pixels are, so it can be erased, moved,
   * transformed and faded like a picture.
   */
  baked = $state(false)
  /** A smart object's contents and where they land (core/smart.ts); null for every other kind. */
  smart = $state.raw<SmartPlacement | null>(null)
  /** A text layer's words and placement (core/textplace.ts, D-105); null for every other kind. */
  text = $state.raw<TextPlacement | null>(null)
  /**
   * Blending Options and effects (core/layerstyle.ts, D-093). Never edited in
   * place: a change sets a new object, so undo swaps objects.
   */
  style = $state.raw<LayerStyle | null>(null)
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

  static gradient(name: string, width: number, height: number, value: GradientValue): Layer {
    const l = new Layer(name, width, height)
    l.kind = 'gradient'
    l.gradientValue = $state.snapshot(value)
    return l
  }

  static gradientMap(name: string, width: number, height: number, value: GradientValue): Layer {
    const l = new Layer(name, width, height)
    l.kind = 'gradientMap'
    l.gradientValue = $state.snapshot(value)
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
    l.gradientValue = this.gradientValue ? $state.snapshot(this.gradientValue) : null
    l.baked = this.baked
    // Copies share the contents, as Ctrl+J does in Photoshop.
    l.smart = this.smart
    l.text = this.text
    l.style = this.style ? cloneStyle(this.style) : null
    l.children = this.children.map((child) => child.clone(child.name))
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
  name = $state('')
  /** The file the document was opened from (Save names the result after it). */
  source: string | null
  /** Its colour space when not sRGB (a PSD in Adobe RGB …): shown and exported through it. */
  color: ColorSpace | null = null
  /** Layer Style › Use Global Light: the angle and altitude effects share. */
  light = $state<GlobalLight>({ ...DEFAULT_LIGHT })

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
    return compositeLayers(layers, this.width, this.height)
  }
}

export function pickedLayers(doc: EditorDoc): Layer[] {
  return doc.pickedLayers()
}

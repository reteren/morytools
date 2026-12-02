// Drawing the document into the on-screen canvas: the checkerboard, the
// layers composited among themselves (blend modes see only the layers below,
// never the checkerboard), then the overlays the tools add.

import { ctx2d, newCanvas, type EditorDoc, type Layer } from './doc.svelte'
import { canvasFilterWorks } from './canvasfilter'
import { viewFilter } from './colorspace'
import { colorSpaceInto } from './gpufilters'
import { composite, CompositeCache, previewScaleFor, release, type EffectRunner, type StyleRunner } from './composite'

export interface View {
  zoom: number
  /** Screen position of document pixel (0, 0), CSS pixels. */
  panX: number
  panY: number
}

/** Something that stands in for a layer while a tool works on it (a stroke preview, a moved selection). */
export type LayerOverride = (layer: Layer) => { canvas: HTMLCanvasElement; x: number; y: number } | null

export class Renderer {
  private checker: CanvasPattern | null = null
  private checkerColors = ''

  /** Pictures, effect results and gradients kept between frames (core/composite.ts). */
  readonly cache = new CompositeCache()

  /** The document as last shown (effects, adjustments and blending applied), while it stays cached. */
  private shown: HTMLCanvasElement | null = null
  /** The document `shown` is of: two open pictures can be the same size. */
  private shownOf: EditorDoc | null = null

  constructor(
    private readonly screen: HTMLCanvasElement,
    private readonly effectRunner?: EffectRunner,
    private readonly onReady?: () => void,
    private readonly styleRunner?: StyleRunner,
  ) {}

  private pattern(g: CanvasRenderingContext2D, light: string, dark: string): CanvasPattern | null {
    const key = light + dark
    if (!this.checker || this.checkerColors !== key) {
      const tile = newCanvas(16, 16)
      const t = ctx2d(tile)
      t.fillStyle = light
      t.fillRect(0, 0, 16, 16)
      t.fillStyle = dark
      t.fillRect(0, 0, 8, 8)
      t.fillRect(8, 8, 8, 8)
      this.checker = g.createPattern(tile, 'repeat')
      this.checkerColors = key
    }
    return this.checker
  }

  /** The screen-sized picture the profile is converted in, where the canvas filter does nothing. */
  private spaced: HTMLCanvasElement | null = null

  /**
   * WebKit: `comp` drawn as it is on screen, then turned into sRGB there by
   * the WebGL shader, so a frame converts the screen's pixels and never the
   * whole document. Without WebGL2 the picture is shown unconverted.
   */
  private drawInSrgb(g: CanvasRenderingContext2D, comp: HTMLCanvasElement, space: NonNullable<EditorDoc['color']>, at: { x: number; y: number; dw: number; dh: number; dpr: number }): void {
    const w = this.screen.width
    const h = this.screen.height
    if (!this.spaced) this.spaced = newCanvas(w, h)
    if (this.spaced.width !== w || this.spaced.height !== h) {
      this.spaced.width = w
      this.spaced.height = h
    }
    const s = ctx2d(this.spaced)
    s.setTransform(1, 0, 0, 1, 0, 0)
    s.clearRect(0, 0, w, h)
    s.setTransform(at.dpr, 0, 0, at.dpr, 0, 0)
    s.imageSmoothingEnabled = g.imageSmoothingEnabled
    s.imageSmoothingQuality = g.imageSmoothingQuality
    s.drawImage(comp, at.x, at.y, at.dw, at.dh)
    colorSpaceInto(this.spaced, this.spaced, space.tables, space.matrix)
    g.save()
    g.setTransform(1, 0, 0, 1, 0, 0)
    g.drawImage(this.spaced, 0, 0)
    g.restore()
  }

  draw(doc: EditorDoc, view: View, override: LayerOverride, colors: { light: string; dark: string }): void {
    const dpr = window.devicePixelRatio || 1
    const cssW = this.screen.clientWidth
    const cssH = this.screen.clientHeight
    const w = Math.max(1, Math.round(cssW * dpr))
    const h = Math.max(1, Math.round(cssH * dpr))
    if (this.screen.width !== w || this.screen.height !== h) {
      this.screen.width = w
      this.screen.height = h
    }
    const g = ctx2d(this.screen)
    g.setTransform(1, 0, 0, 1, 0, 0)
    g.clearRect(0, 0, w, h)
    g.setTransform(dpr, 0, 0, dpr, 0, 0)

    // The document's own pixels first, at 1:1 (cached between frames), then scaled once.
    const comp = composite(doc.layers, doc.width, doc.height, {
      override,
      effectRunner: this.effectRunner,
      styleRunner: this.styleRunner,
      light: doc.light,
      onReady: this.onReady,
      cache: this.cache,
      // Styled layers preview at the screen's resolution, and only what is on screen, first (3.3.1).
      previewScale: previewScaleFor(view.zoom * dpr),
      visible: { x: -view.panX / view.zoom, y: -view.panY / view.zoom, width: cssW / view.zoom, height: cssH / view.zoom },
    })

    const x = view.panX
    const y = view.panY
    const dw = doc.width * view.zoom
    const dh = doc.height * view.zoom
    g.save()
    g.shadowColor = 'rgba(0,0,0,0.55)'
    g.shadowBlur = 12
    g.fillStyle = colors.light
    g.fillRect(x, y, dw, dh)
    g.restore()
    const p = this.pattern(g, colors.light, colors.dark)
    if (p) {
      g.save()
      g.translate(x, y)
      g.fillStyle = p
      g.fillRect(0, 0, dw, dh)
      g.restore()
    }
    g.imageSmoothingEnabled = view.zoom < 2
    g.imageSmoothingQuality = 'high'
    // A document in its own space (Adobe RGB …) is shown in sRGB, as Photoshop shows it.
    if (doc.color && !canvasFilterWorks()) this.drawInSrgb(g, comp, doc.color, { x, y, dw, dh, dpr })
    else {
      if (doc.color) g.filter = viewFilter(doc.color)
      g.drawImage(comp, x, y, dw, dh)
      g.filter = 'none'
    }
    // A provisional picture (a stroke in progress) is made for this frame only.
    this.shownOf = doc
    if (this.cache.store.holds(comp)) this.shown = comp
    else {
      this.shown = null
      release(comp)
    }
  }

  /**
   * The colour of document pixel (x, y) as it is shown: what the eyedropper
   * reads, so effect and adjustment layers count (author, 2.7.11). Null when
   * the last picture is gone (then the caller composites itself).
   */
  pixel(doc: EditorDoc, x: number, y: number): Uint8ClampedArray | null {
    const c = this.picture(doc)
    return c ? ctx2d(c).getImageData(x, y, 1, 1).data : null
  }

  /** The whole picture as last shown, while it stays cached (the Crop tool stretches it). */
  picture(doc: EditorDoc): HTMLCanvasElement | null {
    const c = this.shown
    if (!c || this.shownOf !== doc || c.width !== doc.width || c.height !== doc.height || !this.cache.store.holds(c)) return null
    return c
  }

  /** Pixel grid when zoomed in far enough to place single pixels. */
  grid(doc: EditorDoc, view: View, color: string): void {
    if (view.zoom < 8) return
    const g = ctx2d(this.screen)
    const cssW = this.screen.clientWidth
    const cssH = this.screen.clientHeight
    const x0 = Math.max(0, Math.floor(-view.panX / view.zoom))
    const y0 = Math.max(0, Math.floor(-view.panY / view.zoom))
    const x1 = Math.min(doc.width, Math.ceil((cssW - view.panX) / view.zoom))
    const y1 = Math.min(doc.height, Math.ceil((cssH - view.panY) / view.zoom))
    g.save()
    g.strokeStyle = color
    g.lineWidth = 1
    g.beginPath()
    for (let i = x0; i <= x1; i++) {
      const sx = Math.round(view.panX + i * view.zoom) + 0.5
      g.moveTo(sx, view.panY + y0 * view.zoom)
      g.lineTo(sx, view.panY + y1 * view.zoom)
    }
    for (let j = y0; j <= y1; j++) {
      const sy = Math.round(view.panY + j * view.zoom) + 0.5
      g.moveTo(view.panX + x0 * view.zoom, sy)
      g.lineTo(view.panX + x1 * view.zoom, sy)
    }
    g.stroke()
    g.restore()
  }

  /** Marching ants along the selection outline (polylines in document pixels). */
  ants(lines: Float32Array[], view: View, phase: number): void {
    if (lines.length === 0) return
    const g = ctx2d(this.screen)
    g.save()
    g.beginPath()
    for (const line of lines) {
      for (let i = 0; i + 3 < line.length; i += 2) {
        g.moveTo(Math.round(view.panX + line[i]! * view.zoom) + 0.5, Math.round(view.panY + line[i + 1]! * view.zoom) + 0.5)
        g.lineTo(Math.round(view.panX + line[i + 2]! * view.zoom) + 0.5, Math.round(view.panY + line[i + 3]! * view.zoom) + 0.5)
      }
    }
    g.lineWidth = 1
    g.strokeStyle = '#fff'
    g.setLineDash([])
    g.stroke()
    g.strokeStyle = '#000'
    g.setLineDash([4, 4])
    g.lineDashOffset = -phase
    g.stroke()
    g.restore()
  }

  context(): CanvasRenderingContext2D {
    return ctx2d(this.screen)
  }
}

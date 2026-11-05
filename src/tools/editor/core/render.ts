// Drawing the document into the on-screen canvas: the checkerboard, the
// layers composited among themselves (blend modes see only the layers below,
// never the checkerboard), then the overlays the tools add.

import { compositeOp, ctx2d, newCanvas, type EditorDoc, type Layer } from './doc.svelte'

export interface View {
  zoom: number
  /** Screen position of document pixel (0, 0), CSS pixels. */
  panX: number
  panY: number
}

/** Something that stands in for a layer while a tool works on it (a stroke preview, a moved selection). */
export type LayerOverride = (layer: Layer) => { canvas: HTMLCanvasElement; x: number; y: number } | null

export class Renderer {
  private composite: HTMLCanvasElement | null = null
  private checker: CanvasPattern | null = null
  private checkerColors = ''

  constructor(private readonly screen: HTMLCanvasElement) {}

  private compositeCanvas(doc: EditorDoc): HTMLCanvasElement {
    if (!this.composite || this.composite.width !== doc.width || this.composite.height !== doc.height) {
      this.composite = newCanvas(doc.width, doc.height)
    }
    return this.composite
  }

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

    // The document's own pixels first, at 1:1, then scaled once.
    const comp = this.compositeCanvas(doc)
    const c = ctx2d(comp)
    c.globalCompositeOperation = 'source-over'
    c.globalAlpha = 1
    c.clearRect(0, 0, comp.width, comp.height)
    let hasOverride = false
    const overrides = new Map<number, { canvas: HTMLCanvasElement; x: number; y: number } | null>()
    for (const layer of doc.layers) {
      const value = override(layer)
      overrides.set(layer.id, value)
      if (value) hasOverride = true
    }
    if (!hasOverride) {
      c.drawImage(doc.composite(), 0, 0)
    }
    const drawLayer = (layer: Layer): void => {
      if (!hasOverride) return
      if (!layer.visible || layer.opacity <= 0) return
      const o = overrides.get(layer.id) ?? { canvas: layer.canvas, x: layer.x, y: layer.y }
      c.globalAlpha = layer.opacity
      c.globalCompositeOperation = compositeOp(layer.blend)
      if (layer.kind === 'group') c.drawImage(doc.composite(layer.children), 0, 0)
      else c.drawImage(o.canvas, o.x, o.y)
    }
    for (const layer of doc.layers) drawLayer(layer)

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
    g.drawImage(comp, x, y, dw, dh)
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

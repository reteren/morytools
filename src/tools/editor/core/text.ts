// Text layers (D-105): the drawing half. A text layer's pixels are always the
// words drawn through its placement (core/textplace.ts), so scaling, turning
// and mirroring draw the letters again instead of stretching a picture of
// them. Brushes, filters and the rest never touch these pixels; Text to Layer,
// merging or a smart object turn the text into a plain picture first.

import { ctx2d, Layer, newCanvas } from './doc.svelte'
import { docAffine, placedBounds, relativeTo, type TextData } from './textplace'
import { identity, multiply, type Affine } from './transform'

export function fontSpec(font: string, size: number): string {
  return `${size}px "${font}"`
}

function lineHeight(d: TextData): number {
  return Math.ceil(d.size * 1.25)
}

/** The text's own box: the widest line with 2 px each side, lines 1.25 em apart, 2 px above and below. */
export function textBox(d: TextData): { width: number; height: number } {
  const probe = ctx2d(newCanvas(1, 1))
  probe.font = fontSpec(d.font, d.size)
  const lines = d.value.split('\n')
  return {
    width: Math.ceil(Math.max(...lines.map((s) => probe.measureText(s).width))) + 4,
    height: lineHeight(d) * lines.length + 4,
  }
}

/**
 * The em square's top above the baseline for the font set on `g`: the font's
 * ascent scaled so ascent and descent fill one em (the spec's em square, what
 * Chromium's `top` baseline is).
 */
function emAscent(g: CanvasRenderingContext2D, size: number): number {
  const m = g.measureText('Hg')
  const up = m.fontBoundingBoxAscent
  const down = m.fontBoundingBoxDescent
  return up > 0 && down >= 0 ? (size * up) / (up + down) : size * 0.8
}

/** Draws the words into `g` through `m` (the text's own pixels -> g's pixels), clipped to the text's box. */
export function paintText(g: CanvasRenderingContext2D, d: TextData, m: Affine): void {
  const { width, height } = textBox(d)
  const lineH = lineHeight(d)
  g.save()
  g.setTransform(m.a, m.b, m.c, m.d, m.e, m.f)
  g.beginPath()
  g.rect(0, 0, width, height)
  g.clip()
  g.font = fontSpec(d.font, d.size)
  g.fillStyle = `rgb(${d.color[0]}, ${d.color[1]}, ${d.color[2]})`
  // Lines sit on the alphabetic baseline, one em-square ascent below the em
  // top. Not `textBaseline = 'top'`: WebKit puts that higher above the
  // letters than Chromium (3.7 px at 26 px Arial, macOS 15 WKWebView, D-120),
  // so the same layer moved down on a Mac.
  g.textBaseline = 'alphabetic'
  g.textAlign = d.align
  const x = d.align === 'left' ? 2 : d.align === 'center' ? width / 2 : width - 2
  // Half the leading above each line, as the text box lays it out.
  const lead = (lineH - d.size) / 2
  const ascent = emAscent(g, d.size)
  d.value.split('\n').forEach((s, i) => g.fillText(s, x, 2 + lead + i * lineH + ascent))
  g.restore()
}

/** The words in their own box, not turned or scaled: what a free transform starts from. */
export function renderText(d: TextData): HTMLCanvasElement {
  const { width, height } = textBox(d)
  const c = newCanvas(width, height)
  paintText(ctx2d(c), d, identity())
  return c
}

/** A new text layer showing `d` through `m` (the text's own pixels -> document). */
export function textLayer(name: string, d: TextData, m: Affine): Layer {
  const { width, height } = textBox(d)
  const r = placedBounds(m, width, height)
  const rel = relativeTo(m, r.x, r.y)
  const l = new Layer(name, r.width, r.height, r.x, r.y)
  paintText(l.ctx, d, rel)
  l.kind = 'text'
  l.text = { data: d, m: rel }
  return l
}

/** `to` takes what `from` shows besides its pixels: visibility, opacity, blend, lock and style. */
export function carryProps(from: Layer, to: Layer): Layer {
  to.visible = from.visible
  to.opacity = from.opacity
  to.blend = from.blend
  to.locked = from.locked
  to.style = from.style
  return to
}

/** The text layer moved by `t` (document coordinates), drawn again from its words. */
export function mapText(l: Layer, t: Affine): Layer {
  if (!l.text) throw new Error('not a text layer')
  return carryProps(l, textLayer(l.name, l.text.data, multiply(t, docAffine(l.text, l.x, l.y))))
}

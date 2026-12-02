// Exact layer compositing for the editor. Effects are asynchronous because
// their implementation lives in mory-tools.
//
// Speed (author, 2026-11-05: "a few filters and the program is unusable"):
// every layer gets a signature (its id, version, place, look and, for a group,
// its children's). A scope's running signature names the picture after each
// layer, and finished pictures are kept (checkpoints) under it, so panning,
// zooming or editing a layer high in the stack reuses everything below.
//
// Correctness (author: "old frames and deleted effects come back"): an effect
// result is stored under the exact signature of its input. While an effect
// below is still being computed, the picture above it is provisional: nothing
// above is sent to Rust and nothing is kept as a checkpoint, so a result made
// from a stale input can never be shown later as if it were current.

import type { EditorFilter } from '../../../lib/types'
import { drawBlended } from './blend'
import type { Layer } from './doc.svelte'
import { canvasFilterWorks } from './canvasfilter'
import { filterInto, gpuKind, gradientMapInto } from './gpufilters'
import { gradientLut, renderGradient, type GradientValue } from './gradient'
import { DEFAULT_LIGHT, styleActive, styleMargin, styleSpec, type GlobalLight } from './layerstyle'

export type LayerOverride = (layer: Layer) => { canvas: HTMLCanvasElement; x: number; y: number } | null
/** Runs one filter. `signal` aborts a run whose result nobody wants any more. */
export type EffectRunner = (input: HTMLCanvasElement, filter: EditorFilter, signal?: AbortSignal) => Promise<HTMLCanvasElement>

/** One styled layer for Rust (D-093): a region of the document, what is beneath it there and the layer's pixels. */
export interface StyleRequest {
  x: number
  y: number
  width: number
  height: number
  backdrop: Uint8ClampedArray
  layer: Uint8ClampedArray
  /** JSON of `StyleSpec` (wire.rs). */
  spec: string
  /**
   * Names `backdrop` and `layer` for Rust to keep; when they are empty, Rust reuses the ones it
   * kept under this name, and answers an empty array if it no longer has them.
   */
  pixelsKey?: string
  /** The rect `backdrop` and `layer` cover when it is larger than the region (it holds it). */
  pixelsRect?: Rect
  /**
   * Below 1: a preview, every rect above in pixels of the document shrunk this much, the style
   * shrunk with it in Rust (`StyleSpec::scaled`).
   */
  scale?: number
}
/** Draws one styled layer over its backdrop; resolves to the region's new RGBA. */
export type StyleRunner = (req: StyleRequest, signal?: AbortSignal) => Promise<Uint8ClampedArray>

/** What the exact compositor (`compositeComplete`) runs things with. */
export interface Runners {
  effect: EffectRunner
  style?: StyleRunner
  light?: GlobalLight
}

const EFFECT_KINDS = new Set(['modifier', 'effect', 'gradientMap'])

export function isEffectKind(layer: Layer): boolean {
  return EFFECT_KINDS.has(layer.kind)
}

interface EffectEntry {
  /**
   * The last finished result and the input it was made from. Shown again only
   * for that same input (author, mory3: a re-enabled effect flashed the
   * picture from the last time it was on).
   */
  last: { key: string; canvas: HTMLCanvasElement } | null
  inflight: { key: string; abort: AbortController } | null
  failed: string | null
  /**
   * A styled layer's last picture is also shown while the next one is made, but only over the
   * same backdrop and the same layer pixels (`input`, `base`): then only the style has moved on.
   */
  styled?: { input: string; base: string; at: number }
  /**
   * The last preview of a styled layer (3.3.1): drawn at the screen's resolution while a slider
   * moves, a small piece stretched over `rect` (document pixels). Shown like `last`, whichever
   * is newer (`at`), over the same backdrop and layer pixels.
   */
  glimpse?: { key: string; piece: HTMLCanvasElement; rect: Rect; input: string; base: string; at: number }
  /** The preview on its way (one at a time; it does not wait for the full picture). */
  glimpsing?: boolean
  /** The settings shown since `t`: the full picture waits until they have held still. */
  since?: { key: string; t: number }
  settle?: ReturnType<typeof setTimeout>
}

/** Least-recently-used store of document-sized canvases, bounded in bytes. */
class CanvasStore {
  private readonly items = new Map<string, HTMLCanvasElement>()
  constructor(
    private readonly budget: number,
    private readonly onEvict: (key: string, c: HTMLCanvasElement) => void = () => {},
  ) {}

  /** Whether `c` is kept here (a picture the caller must not release). */
  holds(c: HTMLCanvasElement): boolean {
    for (const v of this.items.values()) if (v === c) return true
    return false
  }

  get(key: string): HTMLCanvasElement | undefined {
    const c = this.items.get(key)
    if (c) {
      this.items.delete(key)
      this.items.set(key, c)
    }
    return c
  }

  has(key: string): boolean {
    return this.items.has(key)
  }

  set(key: string, c: HTMLCanvasElement): void {
    this.items.delete(key)
    this.items.set(key, c)
    let bytes = 0
    for (const v of this.items.values()) bytes += v.width * v.height * 4
    for (const [k, v] of this.items) {
      if (bytes <= this.budget || this.items.size <= 3) break
      bytes -= v.width * v.height * 4
      this.items.delete(k)
      this.onEvict(k, v)
    }
  }

  clear(): void {
    this.items.clear()
  }
}

export class CompositeCache {
  // Checkpoints ('c') and gradient-map results ('m') are only ever read right
  // away, so an evicted one goes back to the pool at once. Effect results
  // ('e') may still be an effect's `last` picture and are left to the GC.
  readonly store = new CanvasStore(384 * 1024 * 1024, (key, c) => {
    if (key[0] === 'c' || key[0] === 'm') release(c)
  })
  readonly effects = new Map<number, EffectEntry>()
  readonly gradients = new Map<number, { key: string; canvas: HTMLCanvasElement }>()
  /** Tight bounds of a styled layer's pixels, relative to its canvas, by layer id and version. */
  readonly bounds = new Map<number, { version: number; canvas: HTMLCanvasElement; rect: Rect | null }>()
  /** The pixels Rust last kept for each styled layer (and preview scale): the next run sends the style alone. */
  readonly uploaded = new Map<string, { content: string; rect: Rect; pixelsKey: string }>()
  running = 0

  clear(): void {
    this.store.clear()
    for (const e of this.effects.values()) {
      e.inflight?.abort.abort()
      clearTimeout(e.settle)
    }
    this.effects.clear()
    this.gradients.clear()
    this.bounds.clear()
    this.uploaded.clear()
  }
}

export interface CompositeOptions {
  override?: LayerOverride
  /**
   * The screen's pixels per document pixel, rounded up to 1/2, 1/4 …: below 1, a styled layer
   * whose picture is not made yet shows a preview at that size first (3.3.1).
   */
  previewScale?: number
  /** The document pixels on screen: a preview draws only them, and the reach of the effects round them. */
  visible?: Rect
  effectRunner?: EffectRunner
  styleRunner?: StyleRunner
  light?: GlobalLight
  onReady?: () => void
  cache?: CompositeCache
}

/** At most this many effects are computed at once; the rest wait for the next frame. */
const MAX_RUNNING = 2

// Scratch canvases (author, 2026-11-06: heavy smudging under two gradient
// maps crashed the GPU process and every layer came back empty). A frame
// used to make several document-sized canvases and leave them to the GC; on
// 3000x2000 each is ~24 MB of video memory, dozens of times a second.
// Canvases a frame is done with come back here and are reused; the pool
// keeps a few and shrinks the rest to nothing, which frees their memory at
// once instead of whenever the GC runs.
const pool: HTMLCanvasElement[] = []
const POOL_MAX = 6

function canvas(width: number, height: number): HTMLCanvasElement {
  const w = Math.max(1, Math.round(width))
  const h = Math.max(1, Math.round(height))
  const i = pool.findIndex((c) => c.width === w && c.height === h)
  if (i >= 0) {
    const c = pool.splice(i, 1)[0]!
    const g = c.getContext('2d')
    if (g && typeof g.reset === 'function') g.reset()
    else {
      c.width = 0
      c.width = w
    }
    return c
  }
  const c = document.createElement('canvas')
  c.width = w
  c.height = h
  return c
}

/** Forgets the pooled canvases (after the GPU dropped them). */
export function clearScratch(): void {
  for (const c of pool.splice(0)) {
    c.width = 0
    c.height = 0
  }
}

/** Gives back a canvas nothing refers to any more. */
export function release(c: HTMLCanvasElement | null | undefined): void {
  if (!c || c.width === 0 || pool.includes(c)) return
  pool.push(c)
  while (pool.length > POOL_MAX) {
    const old = pool.shift()!
    old.width = 0
    old.height = 0
  }
}

function context(c: HTMLCanvasElement): CanvasRenderingContext2D {
  const g = c.getContext('2d')
  if (!g) throw new Error('2D canvas is not available')
  return g
}

function copy(src: HTMLCanvasElement): HTMLCanvasElement {
  const out = canvas(src.width, src.height)
  context(out).drawImage(src, 0, 0)
  return out
}

function amountOf(layer: Layer): number {
  return Math.max(0, Math.min(1, layer.opacity))
}

/** Draws `src` (already in document space) onto `acc` with the layer's opacity, blend and mask. */
function drawOnto(acc: HTMLCanvasElement, src: HTMLCanvasElement, x: number, y: number, layer: Layer): void {
  let source = src
  let sx = x
  let sy = y
  if (layer.mask) {
    const m = canvas(acc.width, acc.height)
    const g = context(m)
    g.drawImage(src, x, y)
    g.globalCompositeOperation = 'destination-in'
    g.drawImage(layer.mask, 0, 0)
    source = m
    sx = 0
    sy = 0
  }
  drawBlended(context(acc), source, sx, sy, layer.blend, amountOf(layer))
  if (source !== src) release(source)
}

function filterFor(layer: Layer): EditorFilter | null {
  if (!layer.filterKind) return null
  return { kind: layer.filterKind, ...layer.filterParams } as EditorFilter
}

/**
 * Where an effect layer acts, with its opacity: a baked filter acts where its
 * own pixels are (moved, rotated or erased like any layer), an unbaked one
 * everywhere its mask lets it. Null means "everywhere, fully".
 */
function coverage(layer: Layer, width: number, height: number, source: { canvas: HTMLCanvasElement; x: number; y: number } | null): HTMLCanvasElement | null {
  const alpha = amountOf(layer)
  if (!layer.baked && !layer.mask && alpha >= 1) return null
  const out = canvas(width, height)
  const g = context(out)
  if (layer.baked) {
    const s = source ?? { canvas: layer.canvas, x: layer.x, y: layer.y }
    g.drawImage(s.canvas, s.x, s.y)
    if (layer.mask) {
      g.globalCompositeOperation = 'destination-in'
      g.drawImage(layer.mask, 0, 0)
    }
  } else if (layer.mask) {
    g.drawImage(layer.mask, 0, 0)
  } else {
    g.fillStyle = '#fff'
    g.fillRect(0, 0, width, height)
  }
  if (alpha < 1) {
    g.globalCompositeOperation = 'destination-in'
    g.globalAlpha = alpha
    g.fillStyle = '#fff'
    g.fillRect(0, 0, width, height)
  }
  return out
}

/**
 * The effect's result put over what is below: blended with the layer's blend
 * mode, then mixed in by its coverage. Never returns `acc`, nor `filtered`
 * unless it is `own` (made for this call alone: it may be returned or
 * released). The caller may keep drawing on the result.
 */
function blendEffect(acc: HTMLCanvasElement, filtered: HTMLCanvasElement, layer: Layer, cov: HTMLCanvasElement | null, own = false): HTMLCanvasElement {
  let blended = filtered
  if (layer.blend !== 'normal') {
    blended = copy(acc)
    drawBlended(context(blended), filtered, 0, 0, layer.blend)
    if (own) release(filtered)
  }
  if (!cov) return blended !== filtered ? blended : own ? filtered : copy(filtered)
  const t1 = copy(acc)
  const a = context(t1)
  a.globalCompositeOperation = 'destination-out'
  a.drawImage(cov, 0, 0)
  const t2 = copy(blended)
  const b = context(t2)
  b.globalCompositeOperation = 'destination-in'
  b.drawImage(cov, 0, 0)
  a.globalCompositeOperation = 'lighter'
  a.drawImage(t2, 0, 0)
  a.globalCompositeOperation = 'source-over'
  release(t2)
  if (blended !== filtered || own) release(blended)
  return t1
}

// Gradient maps run on the GPU as an SVG filter on a canvas draw (author,
// 2026-11-05: smudging under two gradient maps crawled; the per-pixel loop in
// JS cost ~70 ms a map on 3000x2000, the filter ~2 ms). Luma (BT.601, as
// before) goes through the 256-entry LUT per channel; the LUT's opacity mixes
// the mapped colour over the original (atop keeps the original alpha).
const SVG_NS = 'http://www.w3.org/2000/svg'
const mapFilters = new Map<string, string>()
let mapHost: SVGSVGElement | null = null
let mapSerial = 0

function mapFilter(value: GradientValue): string {
  const key = JSON.stringify([value.gradient, !!value.params.reverse])
  const known = mapFilters.get(key)
  if (known) {
    mapFilters.delete(key)
    mapFilters.set(key, known)
    return known
  }
  if (!mapHost) {
    mapHost = document.createElementNS(SVG_NS, 'svg')
    mapHost.setAttribute('width', '0')
    mapHost.setAttribute('height', '0')
    mapHost.setAttribute('aria-hidden', 'true')
    mapHost.style.position = 'absolute'
    mapHost.style.pointerEvents = 'none'
    document.body.appendChild(mapHost)
  }
  const lut = gradientLut(value.gradient, 256)
  const table = (k: number): string => {
    const v = Array.from({ length: 256 }, (_, i) => (lut[(value.params.reverse ? 255 - i : i) * 4 + k]! / 255).toFixed(4))
    return v.join(' ')
  }
  const id = `mory-gmap-${++mapSerial}`
  const luma = '0.299 0.587 0.114 0 0'
  const f = document.createElementNS(SVG_NS, 'filter')
  f.id = id
  f.setAttribute('color-interpolation-filters', 'sRGB')
  f.setAttribute('x', '0')
  f.setAttribute('y', '0')
  f.setAttribute('width', '100%')
  f.setAttribute('height', '100%')
  f.innerHTML =
    `<feColorMatrix in="SourceGraphic" type="matrix" values="${luma} ${luma} ${luma} 0 0 0 0 1" result="l"/>` +
    `<feComponentTransfer in="l" result="c"><feFuncR type="table" tableValues="${table(0)}"/><feFuncG type="table" tableValues="${table(1)}"/><feFuncB type="table" tableValues="${table(2)}"/></feComponentTransfer>` +
    `<feColorMatrix in="SourceGraphic" type="matrix" values="0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 ${luma}" result="y"/>` +
    `<feComponentTransfer in="y" result="a"><feFuncA type="table" tableValues="${table(3)}"/></feComponentTransfer>` +
    `<feComposite in="c" in2="a" operator="in" result="m"/>` +
    `<feComposite in="m" in2="SourceGraphic" operator="atop"/>`
  mapHost.appendChild(f)
  const url = `url(#${id})`
  mapFilters.set(key, url)
  // A slider drag makes a new map per step: keep the last few only.
  while (mapFilters.size > 24) {
    const [oldKey, oldUrl] = mapFilters.entries().next().value!
    mapFilters.delete(oldKey)
    mapHost.querySelector(`#${oldUrl.slice(5, -1)}`)?.remove()
  }
  return url
}

// WebKit (the Mac build) applies no Canvas 2D filter: there the map runs as a
// WebGL shader with the same steps (gpufilters.ts), on the CPU as the last resort.
const mapLuts = new Map<string, Uint8ClampedArray>()

function mapLut(value: GradientValue): Uint8ClampedArray {
  const key = JSON.stringify([value.gradient, !!value.params.reverse])
  const known = mapLuts.get(key)
  if (known) return known
  const lut = gradientLut(value.gradient, 256)
  const out = new Uint8ClampedArray(1024)
  for (let i = 0; i < 256; i++) {
    const from = (value.params.reverse ? 255 - i : i) * 4
    for (let k = 0; k < 4; k++) out[i * 4 + k] = lut[from + k]!
  }
  mapLuts.set(key, out)
  while (mapLuts.size > 24) mapLuts.delete(mapLuts.keys().next().value!)
  return out
}

function mapPixels(out: HTMLCanvasElement, src: HTMLCanvasElement, lut: Uint8ClampedArray): void {
  const g = out.getContext('2d', { willReadFrequently: true })!
  g.globalCompositeOperation = 'copy'
  g.drawImage(src, 0, 0)
  g.globalCompositeOperation = 'source-over'
  const img = g.getImageData(0, 0, out.width, out.height)
  const d = img.data
  for (let i = 0; i < d.length; i += 4) {
    if (d[i + 3] === 0) continue
    const l = Math.min(255, Math.max(0, 0.299 * d[i]! + 0.587 * d[i + 1]! + 0.114 * d[i + 2]!))
    const j = Math.min(254, Math.floor(l))
    const f = l - j
    const at = (k: number): number => lut[j * 4 + k]! + (lut[(j + 1) * 4 + k]! - lut[j * 4 + k]!) * f
    const ta = at(3) / 255
    for (let k = 0; k < 3; k++) d[i + k] = at(k) * ta + d[i + k]! * (1 - ta)
  }
  g.putImageData(img, 0, 0)
}

function gradientMapped(acc: HTMLCanvasElement, layer: Layer): HTMLCanvasElement {
  const out = canvas(acc.width, acc.height)
  if (!canvasFilterWorks()) {
    const lut = mapLut(layer.gradientValue!)
    if (!gradientMapInto(out, acc, lut)) mapPixels(out, acc, lut)
    return out
  }
  const g = context(out)
  g.filter = mapFilter(layer.gradientValue!)
  g.drawImage(acc, 0, 0)
  g.filter = 'none'
  return out
}

function gradientCanvas(layer: Layer, width: number, height: number, cache: CompositeCache, shift: { x: number; y: number } | null = null): HTMLCanvasElement {
  let value = layer.gradientValue!
  if (shift && (shift.x || shift.y)) {
    // Being dragged by the move tool: the centre follows the pointer.
    const c = value.params.center ?? { x: width / 2, y: height / 2 }
    value = { ...value, params: { ...value.params, center: { x: c.x + shift.x, y: c.y + shift.y } } }
  }
  const key = `${width}x${height}:${JSON.stringify(value)}`
  let entry = cache.gradients.get(layer.id)
  if (!entry || entry.key !== key) {
    const out = canvas(width, height)
    renderGradient(out, value.gradient, value.style, value.params, width, height)
    entry = { key, canvas: out }
    cache.gradients.set(layer.id, entry)
  }
  return entry.canvas
}

/** Short stable hash of a string (cyrb53). */
function hash(s: string): string {
  let h1 = 0xdeadbeef
  let h2 = 0x41c6ce57
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i)
    h1 = Math.imul(h1 ^ c, 2654435761)
    h2 = Math.imul(h2 ^ c, 1597334677)
  }
  h1 = Math.imul(h1 ^ (h1 >>> 16), 2246822507) ^ Math.imul(h2 ^ (h2 >>> 13), 3266489909)
  h2 = Math.imul(h2 ^ (h2 >>> 16), 2246822507) ^ Math.imul(h1 ^ (h1 >>> 13), 3266489909)
  return (4294967296 * (2097151 & h2) + (h1 >>> 0)).toString(36)
}

function shows(layer: Layer): boolean {
  return layer.visible && layer.opacity > 0
}

let volatileSerial = 0

/** Orders a styled layer's pictures: one made from older settings never replaces a newer one shown. */
let styleSerial = 0

/** Composite one scope, bottom to top. A modifier only sees the accumulator below it. */
// ---- layer styles (core/layerstyle.ts, D-093) -----------------------------------

interface Rect {
  x: number
  y: number
  width: number
  height: number
}

/** A layer whose style changes how it looks: drawn by Rust over what is beneath. */
export function styled(layer: Layer): boolean {
  return !isEffectKind(layer) && layer.kind !== 'group' && styleActive(layer.style)
}

/** Tight bounds of the non-transparent pixels of `c`, in its own coordinates. */
function alphaBounds(c: HTMLCanvasElement): Rect | null {
  const d = context(c).getImageData(0, 0, c.width, c.height).data
  let x0 = c.width
  let y0 = c.height
  let x1 = -1
  let y1 = -1
  for (let y = 0; y < c.height; y++) {
    const row = y * c.width * 4
    for (let x = 0; x < c.width; x++) {
      if (d[row + x * 4 + 3] === 0) continue
      if (x < x0) x0 = x
      if (x > x1) x1 = x
      if (y < y0) y0 = y
      y1 = y
    }
  }
  return x1 < 0 ? null : { x: x0, y: y0, width: x1 - x0 + 1, height: y1 - y0 + 1 }
}

/** The layer's own pixels (mask applied) over `r` (document coordinates), straight RGBA. */
function stylePixels(layer: Layer, r: Rect, src: { canvas: HTMLCanvasElement; x: number; y: number }, docW: number, docH: number, cache: CompositeCache): HTMLCanvasElement {
  const c = canvas(r.width, r.height)
  const g = context(c)
  if (layer.kind === 'gradient') {
    if (layer.gradientValue) {
      const shift = src.canvas === layer.canvas ? null : { x: src.x - layer.x, y: src.y - layer.y }
      g.drawImage(gradientCanvas(layer, docW, docH, cache, shift && (shift.x || shift.y) ? shift : null), -r.x, -r.y)
    }
  } else {
    g.drawImage(src.canvas, src.x - r.x, src.y - r.y)
  }
  if (layer.mask) {
    g.globalCompositeOperation = 'destination-in'
    g.drawImage(layer.mask, -r.x, -r.y)
    g.globalCompositeOperation = 'source-over'
  }
  return c
}

/**
 * The region Rust renders a styled layer over: its pixels' bounds grown by the effects' reach,
 * no further than that reach beyond the document (nothing further out can touch what shows).
 */
function styleRegion(layer: Layer, src: { canvas: HTMLCanvasElement; x: number; y: number }, docW: number, docH: number, cache: CompositeCache, slack = 0): Rect | null {
  let b: Rect | null
  if (layer.kind === 'fill' || layer.kind === 'gradient') b = { x: 0, y: 0, width: docW, height: docH }
  else {
    let entry = cache.bounds.get(layer.id)
    if (!entry || entry.version !== layer.version || entry.canvas !== src.canvas) {
      entry = { version: layer.version, canvas: src.canvas, rect: alphaBounds(src.canvas) }
      cache.bounds.set(layer.id, entry)
    }
    b = entry.rect ? { x: entry.rect.x + src.x, y: entry.rect.y + src.y, width: entry.rect.width, height: entry.rect.height } : null
  }
  if (!b) return null
  const m = styleMargin(layer.style!) + slack
  const x0 = Math.max(b.x - m, -m)
  const y0 = Math.max(b.y - m, -m)
  const x1 = Math.min(b.x + b.width + m, docW + m)
  const y1 = Math.min(b.y + b.height + m, docH + m)
  if (x1 <= x0 || y1 <= y0) return null
  return { x: x0, y: y0, width: x1 - x0, height: y1 - y0 }
}

const NO_PIXELS = new Uint8ClampedArray(0)

/** How much further the pixels kept in Rust reach than the style does now: a growing Size or Distance stays inside them. */
const KEPT_SLACK = 128

const holds = (a: Rect, b: Rect): boolean => b.x >= a.x && b.y >= a.y && b.x + b.width <= a.x + a.width && b.y + b.height <= a.y + a.height

/**
 * What Rust needs for one styled layer over `acc`, or null when the layer has no pixels. With
 * `kept` (the signatures of the backdrop and of the layer's own pixels) Rust keeps the pixels,
 * and while they stay the same only the style goes out: reading them back and sending them cost
 * more than drawing the style (3.3.0).
 */
function styleRequest(layer: Layer, acc: HTMLCanvasElement, src: { canvas: HTMLCanvasElement; x: number; y: number }, light: GlobalLight, cache: CompositeCache, kept?: string, scale = 1, view?: Rect): StyleRequest | null {
  const whole = styleRegion(layer, src, acc.width, acc.height, cache)
  // A preview of what is on screen: the pixels within the effects' reach of it are all it needs.
  const reach = view ? styleMargin(layer.style!) : 0
  const r = whole && view ? meet(whole, grow(view, reach)) : whole
  if (!r) return null
  const spec = styleSpec(layer.style!, layer.blend, layer.opacity, light)
  const shrunk = scale < 1
  // A rect in the pixels of the picture Rust draws (the document's, or the preview's).
  const at = (q: Rect): Rect => (shrunk ? shrink(q, scale) : q)
  const slot = view || shrunk ? `${layer.id}@${scale}${view ? 'v' : ''}` : String(layer.id)
  const up = cache.uploaded.get(slot)
  if (kept && up && up.content === kept && holds(up.rect, r)) {
    return { ...at(r), backdrop: NO_PIXELS, layer: NO_PIXELS, spec, pixelsKey: up.pixelsKey, pixelsRect: at(up.rect), scale }
  }
  // Kept pixels reach KEPT_SLACK further than the style does, so the next settings fit in them.
  const slack = kept ? styleRegion(layer, src, acc.width, acc.height, cache, KEPT_SLACK) ?? r : r
  const u = view ? meet(slack, grow(view, reach + KEPT_SLACK)) ?? r : slack
  const p = at(u)
  const pixelsKey = kept ? `${kept}@${scale}:${u.x},${u.y},${u.width},${u.height}` : undefined
  if (kept && pixelsKey) cache.uploaded.set(slot, { content: kept, rect: u, pixelsKey })
  const back = canvas(p.width, p.height)
  const own = stylePixels(layer, u, src, acc.width, acc.height, cache)
  let ownPixels: HTMLCanvasElement = own
  const gb = context(back)
  if (shrunk) {
    // Both shrunk the same way, smoothly (a 4 × 4 average, not every fourth pixel).
    gb.imageSmoothingQuality = 'high'
    gb.setTransform(scale, 0, 0, scale, -p.x, -p.y)
    gb.drawImage(acc, 0, 0)
    ownPixels = canvas(p.width, p.height)
    const go = context(ownPixels)
    go.imageSmoothingQuality = 'high'
    go.setTransform(scale, 0, 0, scale, u.x * scale - p.x, u.y * scale - p.y)
    go.drawImage(own, 0, 0)
  } else gb.drawImage(acc, -u.x, -u.y)
  const req: StyleRequest = {
    ...at(r),
    backdrop: gb.getImageData(0, 0, p.width, p.height).data,
    layer: context(ownPixels).getImageData(0, 0, p.width, p.height).data,
    spec,
    pixelsKey,
    pixelsRect: kept ? p : undefined,
    scale,
  }
  release(back)
  release(own)
  if (ownPixels !== own) release(ownPixels)
  return req
}

/** Where `a` and `b` overlap, or null. */
function meet(a: Rect, b: Rect): Rect | null {
  const x = Math.max(a.x, b.x)
  const y = Math.max(a.y, b.y)
  const x1 = Math.min(a.x + a.width, b.x + b.width)
  const y1 = Math.min(a.y + a.height, b.y + b.height)
  return x1 > x && y1 > y ? { x, y, width: x1 - x, height: y1 - y } : null
}

function grow(q: Rect, m: number): Rect {
  return { x: q.x - m, y: q.y - m, width: q.width + 2 * m, height: q.height + 2 * m }
}

/** `q` (document pixels) in the pixels of a picture `scale` times as large, covering it whole. */
function shrink(q: Rect, scale: number): Rect {
  const x = Math.floor(q.x * scale)
  const y = Math.floor(q.y * scale)
  return { x, y, width: Math.ceil((q.x + q.width) * scale) - x, height: Math.ceil((q.y + q.height) * scale) - y }
}

/** The screen's pixels per document pixel rounded up to 1, 1/2, 1/4 … 1/16: a preview's size. */
export function previewScaleFor(screenPerDoc: number): number {
  if (!(screenPerDoc > 0) || screenPerDoc >= 1) return 1
  return 2 ** Math.ceil(Math.log2(Math.max(screenPerDoc, 1 / 16)))
}

/** How long the settings must hold still before the full picture is made (a slider let go). */
const SETTLE_MS = 200

/** `acc` with the region Rust drew put back into it (a new canvas; `acc` is left alone). */
function withRegion(acc: HTMLCanvasElement, req: StyleRequest, pixels: Uint8ClampedArray): HTMLCanvasElement {
  const out = copy(acc)
  const g = context(out)
  const piece = canvas(req.width, req.height)
  context(piece).putImageData(new ImageData(new Uint8ClampedArray(pixels), req.width, req.height), 0, 0)
  g.clearRect(req.x, req.y, req.width, req.height)
  g.drawImage(piece, req.x, req.y)
  release(piece)
  return out
}

export function composite(layers: Layer[], width: number, height: number, options: CompositeOptions = {}): HTMLCanvasElement {
  const cache = options.cache ?? new CompositeCache()
  const override = options.override
  const sources = new Map<Layer, { canvas: HTMLCanvasElement; x: number; y: number }>()

  // Signatures first: cheap, no pixels. A layer a tool is drawing right now is
  // "volatile": it gets a one-off signature, so nothing above it is cached.
  const sigs = new Map<Layer, { sig: string; volatile: boolean; base: string }>()
  const sigOf = (layer: Layer): { sig: string; volatile: boolean; base: string } => {
    let volatile = false
    let content = ''
    if (layer.kind === 'group') {
      const r = chain(layer.children, `g${layer.id}`)
      content = r.sig
      volatile = r.volatile
    } else {
      const o = override?.(layer)
      if (o) {
        sources.set(layer, o)
        volatile = true
      }
    }
    const parts = [
      layer.id, layer.kind, layer.version, layer.x, layer.y, layer.opacity, layer.blend, layer.baked ? 1 : 0,
      layer.filterKind ?? '', JSON.stringify(layer.filterParams), layer.gradientValue ? JSON.stringify(layer.gradientValue) : '',
      layer.kind === 'fill' ? layer.fillColor : '', layer.mask ? 'm' : '', content,
      layer.style ? JSON.stringify(layer.style) + JSON.stringify(options.light ?? DEFAULT_LIGHT) : '',
      volatile ? `v${++volatileSerial}` : '',
    ]
    // The layer's pixels alone: what stays put while the Layer Style dialog changes the style,
    // the mode or the opacity (indices 5, 6 and 14 above).
    const base = hash(parts.filter((_, i) => i !== 5 && i !== 6 && i !== 14).join(','))
    const r = { sig: hash(parts.join(',')), volatile, base }
    sigs.set(layer, r)
    return r
  }
  const chainSigs = new Map<Layer[], { at: string[]; sig: string; volatile: boolean }>()
  const chain = (nodes: Layer[], base: string): { sig: string; volatile: boolean } => {
    let s = base
    let volatile = false
    const at: string[] = []
    for (const layer of nodes) {
      if (shows(layer)) {
        const r = sigOf(layer)
        volatile ||= r.volatile
        s = hash(`${s}|${r.sig}`)
      }
      at.push(s)
    }
    chainSigs.set(nodes, { at, sig: s, volatile })
    return { sig: s, volatile }
  }
  chain(layers, `${width}x${height}`)

  // Forget effects of layers that are gone.
  const alive = new Set<number>()
  const collect = (nodes: Layer[]): void => { for (const l of nodes) { alive.add(l.id); if (l.kind === 'group') collect(l.children) } }
  collect(layers)
  for (const [id, e] of cache.effects) if (!alive.has(id)) { e.inflight?.abort.abort(); cache.effects.delete(id) }

  const schedule = (layer: Layer, key: string, input: HTMLCanvasElement, filter: EditorFilter): void => {
    const runner = options.effectRunner
    if (!runner) return
    let entry = cache.effects.get(layer.id)
    if (!entry) cache.effects.set(layer.id, (entry = { last: null, inflight: null, failed: null }))
    if (entry.failed === key || entry.inflight?.key === key) return
    if (entry.inflight) {
      // Latest wins: the old run's input is history now.
      entry.inflight.abort.abort()
      return
    }
    if (cache.running >= MAX_RUNNING) return
    const abort = new AbortController()
    const run = { key, abort }
    entry.inflight = run
    cache.running++
    const e = entry
    runner(copy(input), filter, abort.signal)
      .then((out) => {
        if (abort.signal.aborted) return
        cache.store.set(`e${layer.id}:${key}`, out)
        e.last = { key, canvas: out }
      })
      .catch(() => {
        if (!abort.signal.aborted) e.failed = key
      })
      .finally(() => {
        cache.running--
        if (e.inflight === run) e.inflight = null
        options.onReady?.()
      })
  }

  /** Returns the new accumulator and whether it is provisional. */
  /** `acc` belongs to the walk: once replaced, it goes back to the pool. */
  const applyEffect = (acc: HTMLCanvasElement, layer: Layer, inputSig: string, inputProv: boolean): { acc: HTMLCanvasElement; prov: boolean } => {
    const over = (filtered: HTMLCanvasElement, own = false): HTMLCanvasElement => {
      const cov = coverage(layer, width, height, sources.get(layer) ?? null)
      const out = blendEffect(acc, filtered, layer, cov, own)
      release(cov)
      release(acc)
      return out
    }
    if (layer.kind === 'gradientMap') {
      if (!layer.gradientValue) return { acc, prov: inputProv }
      const key = `m${layer.id}:${inputSig}:${JSON.stringify(layer.gradientValue)}`
      let filtered = cache.store.get(key)
      let own = false
      if (!filtered) {
        filtered = gradientMapped(acc, layer)
        // Over a picture that changes every frame (a stroke below) nothing is kept.
        if (!inputProv) cache.store.set(key, filtered)
        else own = true
      }
      return { acc: over(filtered, own), prov: inputProv }
    }
    const filter = filterFor(layer)
    if (!filter) return { acc, prov: inputProv }
    const key = `${inputSig}:${JSON.stringify(filter)}`
    const exact = cache.store.get(`e${layer.id}:${key}`)
    if (exact) return { acc: over(exact), prov: inputProv }
    if (gpuKind(filter.kind)) {
      // Filters run on the GPU right here, synchronously (core/gpufilters.ts):
      // no stale result is ever shown in place of the current one.
      const out = canvas(width, height)
      if (filterInto(out, acc, filter, inputProv ? undefined : inputSig)) {
        if (!inputProv) cache.store.set(`e${layer.id}:${key}`, out)
        return { acc: over(out, inputProv), prov: inputProv }
      }
      release(out)
    }
    if (!inputProv) schedule(layer, key, acc, filter)
    // Until the result for this input is ready, the picture shows the input
    // itself, never a result made from an older one.
    const last = cache.effects.get(layer.id)?.last
    return { acc: last && last.key === key ? over(last.canvas) : acc, prov: true }
  }

  /**
   * A styled layer over `acc`. Until Rust's picture for this exact input is ready, the picture is
   * provisional, as with effects: it shows the layer's last styled picture when only its style
   * has changed since (a slider in the Layer Style dialog), else the plain layer. A run is never
   * dropped half-way: Rust cannot stop it, and its picture is the nearest one to show; the next
   * run starts as soon as it is back, with the settings as they are then (author, 3.3.0: the
   * dialog's sliders showed nothing until let go). A layer a tool is moving or painting stays
   * plain until the tool lets go.
   */
  const applyStyle = (acc: HTMLCanvasElement, layer: Layer, inputSig: string, inputProv: boolean, volatile: boolean): { acc: HTMLCanvasElement; prov: boolean } => {
    const src = sources.get(layer) ?? { canvas: layer.canvas, x: layer.x, y: layer.y }
    const plain = (): { acc: HTMLCanvasElement; prov: boolean } => {
      if (layer.kind === 'gradient') {
        const shift = sources.has(layer) ? { x: src.x - layer.x, y: src.y - layer.y } : null
        if (layer.gradientValue) drawOnto(acc, gradientCanvas(layer, width, height, cache, shift), 0, 0, layer)
      } else drawOnto(acc, src.canvas, src.x, src.y, layer)
      return { acc, prov: true }
    }
    const runner = options.styleRunner
    if (!runner) return { ...plain(), prov: inputProv }
    const own = sigs.get(layer)!
    const key = `${inputSig}:${own.sig}`
    const done = cache.store.get(`s${layer.id}:${key}`)
    const entry = cache.effects.get(layer.id)
    if (done) {
      // The picture shown last is the one to keep showing while the next is made: a slider
      // dragged back over values made before must not jump to an older run's picture.
      if (entry) {
        entry.last = { key, canvas: done }
        entry.styled = { input: inputSig, base: own.base, at: ++styleSerial }
      }
      const out = copy(done)
      release(acc)
      return { acc: out, prov: inputProv }
    }
    /**
     * The newest picture while the next is made, when it differs from it in the style only: the
     * last full one, or the last preview stretched over its region of `acc`.
     */
    const nearest = (): { acc: HTMLCanvasElement; prov: boolean } => {
      const same = (m: { input: string; base: string } | undefined): boolean => !!m && m.input === inputSig && m.base === own.base
      const full = entry?.last && same(entry.styled) ? entry.styled!.at : -1
      const g = entry?.glimpse
      const quick = g && same(g) ? g.at : -1
      if (full < 0 && quick < 0) return plain()
      if (g && quick > full) {
        // Off screen (a preview of the screen only) the layer shows plain until the full picture.
        plain()
        const ga = context(acc)
        ga.clearRect(g.rect.x, g.rect.y, g.rect.width, g.rect.height)
        ga.imageSmoothingEnabled = true
        ga.drawImage(g.piece, g.rect.x, g.rect.y, g.rect.width, g.rect.height)
        return { acc, prov: true }
      }
      const out = copy(entry!.last!.canvas)
      release(acc)
      return { acc: out, prov: true }
    }
    if (entry?.last && entry.last.key === key) {
      // The full picture of these very settings (gone from the store, not from here).
      const out = copy(entry.last.canvas)
      release(acc)
      return { acc: out, prov: true }
    }
    if (inputProv || volatile) return plain()
    let e = entry
    if (!e) cache.effects.set(layer.id, (e = { last: null, inflight: null, failed: null }))
    if (e.failed === key) return plain()
    const now = performance.now()
    if (e.since?.key !== key) e.since = { key, t: now }
    const scale = options.previewScale ?? 1
    // Zoomed in on a large layer the screen shows a part of it: the preview draws that part.
    let view: Rect | undefined
    const vis = options.visible
    const whole = vis ? styleRegion(layer, src, width, height, cache) : null
    if (vis && whole) {
      const Q = 64
      const v = { x: Math.floor(vis.x / Q) * Q, y: Math.floor(vis.y / Q) * Q, width: 0, height: 0 }
      v.width = Math.ceil((vis.x + vis.width) / Q) * Q - v.x
      v.height = Math.ceil((vis.y + vis.height) / Q) * Q - v.y
      const part = meet(whole, grow(v, styleMargin(layer.style!)))
      if (part && part.width * part.height < 0.6 * whole.width * whole.height) view = v
    }
    const previewing = scale < 1 || !!view
    const glimpseKey = `${key}@${scale}${view ? `#${view.x},${view.y},${view.width},${view.height}` : ''}`
    const entryRef = e
    const kept = `${inputSig}:${own.base}`
    // A preview first, at the screen's resolution and of the screen only: quick enough to follow a slider (3.3.1).
    if (previewing && !e.glimpsing && e.glimpse?.key !== glimpseKey) {
      const req = styleRequest(layer, acc, src, options.light ?? DEFAULT_LIGHT, cache, kept, scale, view)
      if (req) {
        e.glimpsing = true
        const made = { input: inputSig, base: own.base, at: ++styleSerial }
        runner(req)
          .then((pixels) => {
            if (pixels.length === 0) {
              const slot = `${layer.id}@${scale}${view ? 'v' : ''}`
              if (cache.uploaded.get(slot)?.pixelsKey === req.pixelsKey) cache.uploaded.delete(slot)
              return
            }
            if (Math.max(entryRef.styled?.at ?? 0, entryRef.glimpse?.at ?? 0) > made.at) return
            const piece = canvas(req.width, req.height)
            context(piece).putImageData(new ImageData(new Uint8ClampedArray(pixels), req.width, req.height), 0, 0)
            release(entryRef.glimpse?.piece)
            entryRef.glimpse = {
              key: glimpseKey,
              piece,
              rect: { x: req.x / scale, y: req.y / scale, width: req.width / scale, height: req.height / scale },
              ...made,
            }
          })
          .catch(() => {})
          .finally(() => {
            entryRef.glimpsing = false
            options.onReady?.()
          })
      }
    }
    // The full picture once the settings have held still for a moment (a slider let go).
    if (previewing && now - e.since.t < SETTLE_MS) {
      if (!e.settle) {
        e.settle = setTimeout(() => {
          entryRef.settle = undefined
          options.onReady?.()
        }, SETTLE_MS - (now - e.since.t) + 5)
      }
      return nearest()
    }
    // One full run at a time per layer; when it is back, onReady draws again and starts the next.
    if (e.inflight || cache.running >= MAX_RUNNING) return nearest()
    const req = styleRequest(layer, acc, src, options.light ?? DEFAULT_LIGHT, cache, kept)
    if (!req) return { acc, prov: inputProv }
    const base = copy(acc)
    const abort = new AbortController()
    const run = { key, abort }
    e.inflight = run
    cache.running++
    const made = { input: inputSig, base: own.base, at: ++styleSerial }
    runner(req, abort.signal)
      .then((pixels) => {
        if (abort.signal.aborted) {
          release(base)
          return
        }
        if (pixels.length === 0) {
          // Rust let go of the kept pixels: the next frame sends them again.
          if (cache.uploaded.get(String(layer.id))?.pixelsKey === req.pixelsKey) cache.uploaded.delete(String(layer.id))
          release(base)
          return
        }
        const out = withRegion(base, req, pixels)
        release(base)
        cache.store.set(`s${layer.id}:${key}`, out)
        // A newer picture went up while this one was made (a cached one, the slider back
        // over it, a preview): this one waits in the store for its own settings.
        if (Math.max(entryRef.styled?.at ?? 0, entryRef.glimpse?.at ?? 0) > made.at) return
        entryRef.last = { key, canvas: out }
        entryRef.styled = made
      })
      .catch(() => {
        release(base)
        if (!abort.signal.aborted) entryRef.failed = key
      })
      .finally(() => {
        cache.running--
        if (entryRef.inflight === run) entryRef.inflight = null
        options.onReady?.()
      })
    return nearest()
  }

  const walk = (nodes: Layer[]): { canvas: HTMLCanvasElement; prov: boolean } => {
    const info = chainSigs.get(nodes)!
    // Start from the highest picture already made.
    let start = -1
    for (let i = nodes.length - 1; i >= 0; i--) {
      if (cache.store.has(`c${info.at[i]}`)) { start = i; break }
    }
    if (start === nodes.length - 1) return { canvas: cache.store.get(`c${info.at[start]}`)!, prov: false }
    let acc = start >= 0 ? copy(cache.store.get(`c${info.at[start]}`)!) : canvas(width, height)
    let prov = false
    let prevSig = start >= 0 ? info.at[start]! : ''
    const keep = (sig: string): void => {
      cache.store.set(`c${sig}`, acc)
      acc = copy(acc)
    }
    for (let i = start + 1; i < nodes.length; i++) {
      const layer = nodes[i]!
      if (!shows(layer)) continue
      const own = sigs.get(layer)!
      // The picture under a layer a tool is busy with stays put while it moves.
      if (own.volatile && !prov && prevSig && !cache.store.has(`c${prevSig}`)) keep(prevSig)
      // Drawn without a style now: its old styled picture never stands in again (mory3: a
      // re-enabled effect flashed the picture from the last time it was on).
      if (!isEffectKind(layer) && !styled(layer)) {
        const gone = cache.effects.get(layer.id)
        if (gone) {
          gone.styled = undefined
          release(gone.glimpse?.piece)
          gone.glimpse = undefined
        }
      }
      if (isEffectKind(layer)) {
        const r = applyEffect(acc, layer, prevSig || `empty${width}x${height}`, prov)
        acc = r.acc
        prov = r.prov
        if (!prov && i < nodes.length - 1) keep(info.at[i]!)
      } else if (styled(layer)) {
        const r = applyStyle(acc, layer, prevSig || `empty${width}x${height}`, prov, own.volatile)
        acc = r.acc
        prov = r.prov
        if (!prov && i < nodes.length - 1) keep(info.at[i]!)
      } else if (layer.kind === 'group') {
        const nested = walk(layer.children)
        drawOnto(acc, nested.canvas, 0, 0, layer)
        // A provisional group picture was made for this frame only.
        if (nested.prov) release(nested.canvas)
        prov ||= nested.prov
      } else if (layer.kind === 'gradient') {
        const s = sources.get(layer)
        const shift = s ? { x: s.x - layer.x, y: s.y - layer.y } : null
        if (layer.gradientValue) drawOnto(acc, gradientCanvas(layer, width, height, cache, shift), 0, 0, layer)
      } else {
        const s = sources.get(layer) ?? { canvas: layer.canvas, x: layer.x, y: layer.y }
        drawOnto(acc, s.canvas, s.x, s.y, layer)
      }
      if (own.volatile) prov = true
      prevSig = info.at[i]!
    }
    if (!prov && nodes.length > 0) cache.store.set(`c${info.sig}`, acc)
    return { canvas: acc, prov }
  }

  return walk(layers).canvas
}

/** Export path: waits for every effect and style and never uses a stale result. */
export async function compositeComplete(
  layers: Layer[],
  width: number,
  height: number,
  runners: Runners,
): Promise<HTMLCanvasElement> {
  const gradients = new CompositeCache()
  const runner = runners.effect
  const walk = async (nodes: Layer[]): Promise<HTMLCanvasElement> => {
    let acc = canvas(width, height)
    for (const layer of nodes) {
      if (!shows(layer)) continue
      if (styled(layer) && runners.style) {
        const req = styleRequest(layer, acc, { canvas: layer.canvas, x: layer.x, y: layer.y }, runners.light ?? DEFAULT_LIGHT, gradients)
        if (req) {
          const out = withRegion(acc, req, await runners.style(req))
          release(acc)
          acc = out
        }
        continue
      }
      if (layer.kind === 'group') {
        drawOnto(acc, await walk(layer.children), 0, 0, layer)
      } else if (layer.kind === 'gradientMap') {
        if (layer.gradientValue) acc = blendEffect(acc, gradientMapped(acc, layer), layer, coverage(layer, width, height, null))
      } else if (layer.kind === 'modifier' || layer.kind === 'effect') {
        const filter = filterFor(layer)
        if (filter) {
          let filtered = canvas(width, height)
          if (!filterInto(filtered, acc, filter)) filtered = await runner(copy(acc), filter)
          acc = blendEffect(acc, filtered, layer, coverage(layer, width, height, null))
        }
      } else if (layer.kind === 'gradient') {
        if (layer.gradientValue) drawOnto(acc, gradientCanvas(layer, width, height, gradients), 0, 0, layer)
      } else {
        drawOnto(acc, layer.canvas, layer.x, layer.y, layer)
      }
    }
    return acc
  }
  return walk(layers)
}

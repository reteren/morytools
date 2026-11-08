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
import type { Blend, Layer } from './doc.svelte'
import { filterInto, gpuKind } from './gpufilters'
import { gradientLut, renderGradient, type GradientValue } from './gradient'

export type LayerOverride = (layer: Layer) => { canvas: HTMLCanvasElement; x: number; y: number } | null
/** Runs one filter. `signal` aborts a run whose result nobody wants any more. */
export type EffectRunner = (input: HTMLCanvasElement, filter: EditorFilter, signal?: AbortSignal) => Promise<HTMLCanvasElement>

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
  running = 0

  clear(): void {
    this.store.clear()
    for (const e of this.effects.values()) e.inflight?.abort.abort()
    this.effects.clear()
    this.gradients.clear()
  }
}

export interface CompositeOptions {
  override?: LayerOverride
  effectRunner?: EffectRunner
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

function op(blend: Blend): GlobalCompositeOperation {
  return blend === 'normal' ? 'source-over' : blend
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
  const target = context(acc)
  target.globalAlpha = amountOf(layer)
  target.globalCompositeOperation = op(layer.blend)
  target.drawImage(source, sx, sy)
  target.globalAlpha = 1
  target.globalCompositeOperation = 'source-over'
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
    const g = context(blended)
    g.globalCompositeOperation = op(layer.blend)
    g.drawImage(filtered, 0, 0)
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

function gradientMapped(acc: HTMLCanvasElement, layer: Layer): HTMLCanvasElement {
  const out = canvas(acc.width, acc.height)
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

/** Composite one scope, bottom to top. A modifier only sees the accumulator below it. */
export function composite(layers: Layer[], width: number, height: number, options: CompositeOptions = {}): HTMLCanvasElement {
  const cache = options.cache ?? new CompositeCache()
  const override = options.override
  const sources = new Map<Layer, { canvas: HTMLCanvasElement; x: number; y: number }>()

  // Signatures first: cheap, no pixels. A layer a tool is drawing right now is
  // "volatile": it gets a one-off signature, so nothing above it is cached.
  const sigs = new Map<Layer, { sig: string; volatile: boolean }>()
  const sigOf = (layer: Layer): { sig: string; volatile: boolean } => {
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
      volatile ? `v${++volatileSerial}` : '',
    ]
    const r = { sig: hash(parts.join(',')), volatile }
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
      if (filterInto(out, acc, filter)) {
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
      if (isEffectKind(layer)) {
        const r = applyEffect(acc, layer, prevSig || `empty${width}x${height}`, prov)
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

/** Export path: waits for every effect and never uses a stale result. */
export async function compositeComplete(
  layers: Layer[],
  width: number,
  height: number,
  runner: EffectRunner,
): Promise<HTMLCanvasElement> {
  const gradients = new CompositeCache()
  const walk = async (nodes: Layer[]): Promise<HTMLCanvasElement> => {
    let acc = canvas(width, height)
    for (const layer of nodes) {
      if (!shows(layer)) continue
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

// Exact layer compositing for the editor. Effects are asynchronous because
// their implementation lives in mory-tools; callers receive the last ready
// result while a newer one is being computed.

import type { EditorFilter } from '../../../lib/types'
import type { Blend, Layer } from './doc.svelte'
import { applyGradientMap, renderGradient } from './gradient'

export type LayerOverride = (layer: Layer) => { canvas: HTMLCanvasElement; x: number; y: number } | null
export type EffectRunner = (input: HTMLCanvasElement, filter: EditorFilter) => Promise<HTMLCanvasElement>

interface Entry {
  key: string
  canvas: HTMLCanvasElement | null
  pending?: string
}

export interface CompositeOptions {
  override?: LayerOverride
  effectRunner?: EffectRunner
  onReady?: () => void
  cache?: Map<number, Entry>
  gradientCache?: Map<number, { key: string; canvas: HTMLCanvasElement }>
}

function canvas(width: number, height: number): HTMLCanvasElement {
  const c = document.createElement('canvas')
  c.width = Math.max(1, Math.round(width))
  c.height = Math.max(1, Math.round(height))
  return c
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

function maskLayer(base: HTMLCanvasElement, layer: Layer, width: number, height: number): HTMLCanvasElement {
  if (!layer.mask) return base
  const out = canvas(width, height)
  const g = context(out)
  g.drawImage(base, 0, 0)
  g.globalCompositeOperation = 'destination-in'
  g.drawImage(layer.mask, 0, 0)
  return out
}

function filterFor(layer: Layer): EditorFilter | null {
  if (!layer.filterKind) return null
  return { kind: layer.filterKind, ...layer.filterParams } as EditorFilter
}

function stateKey(layers: Layer[], width: number, height: number): string {
  const walk = (nodes: Layer[]): unknown[] => nodes.map((l) => ({
    id: l.id,
    version: l.version,
    x: l.x,
    y: l.y,
    opacity: l.opacity,
    blend: l.blend,
    visible: l.visible,
    kind: l.kind,
    params: l.filterParams,
    mask: l.mask ? `${l.mask.width}x${l.mask.height}` : '',
    children: l.kind === 'group' ? walk(l.children) : undefined,
  }))
  return `${width}x${height}:${JSON.stringify(walk(layers))}`
}

function coverage(base: HTMLCanvasElement, mask: HTMLCanvasElement | null, alpha: number): HTMLCanvasElement {
  const out = canvas(base.width, base.height)
  const g = context(out)
  if (mask) g.drawImage(mask, 0, 0)
  else {
    g.fillStyle = '#fff'
    g.fillRect(0, 0, out.width, out.height)
  }
  if (alpha !== 1) {
    g.globalCompositeOperation = 'source-in'
    g.globalAlpha = alpha
    g.fillStyle = '#fff'
    g.fillRect(0, 0, out.width, out.height)
    g.globalAlpha = 1
  }
  return out
}

/** Composite one scope, bottom to top. A modifier only sees the accumulator below it. */
export function composite(layers: Layer[], width: number, height: number, options: CompositeOptions = {}): HTMLCanvasElement {
  const result = canvas(width, height)
  const cache = options.cache ?? new Map<number, Entry>()
  const gradientCache = options.gradientCache ?? new Map<number, { key: string; canvas: HTMLCanvasElement }>()
  const override = options.override

  const drawRaster = (acc: HTMLCanvasElement, layer: Layer): void => {
    const source = override?.(layer) ?? { canvas: layer.canvas, x: layer.x, y: layer.y }
    const temp = canvas(width, height)
    context(temp).drawImage(source.canvas, source.x, source.y)
    const masked = maskLayer(temp, layer, width, height)
    const target = context(acc)
    target.globalAlpha = Math.max(0, Math.min(1, layer.opacity))
    target.globalCompositeOperation = op(layer.blend)
    target.drawImage(masked, 0, 0)
    target.globalAlpha = 1
    target.globalCompositeOperation = 'source-over'
  }

  const applyEffect = (acc: HTMLCanvasElement, layer: Layer, below: Layer[]): HTMLCanvasElement => {
    if (layer.kind === 'gradientMap' && layer.gradientValue) {
      const image = context(acc).getImageData(0, 0, width, height)
      const mapped = applyGradientMap(image, layer.gradientValue.gradient, { reverse: layer.gradientValue.params.reverse })
      const filtered = canvas(width, height)
      context(filtered).putImageData(mapped, 0, 0)
      return blendEffect(acc, filtered, layer)
    }
    const filter = filterFor(layer)
    if (!filter) return acc
    const key = `${width}x${height}:${stateKey(below, width, height)}:${layer.id}:${layer.version}:${layer.opacity}:${layer.blend}:${JSON.stringify(filter)}`
    let entry = cache.get(layer.id)
    if (!entry || entry.key !== key) {
      entry = { key, canvas: entry?.canvas ?? null }
      cache.set(layer.id, entry)
      if (options.effectRunner && entry.pending !== key) {
        entry.pending = key
        const input = copy(acc)
        void options.effectRunner(input, filter).then((filtered) => {
          const current = cache.get(layer.id)
          if (current?.key !== key || current.pending !== key) return
          current.canvas = filtered
          current.pending = undefined
          options.onReady?.()
        }).catch(() => {
          const current = cache.get(layer.id)
          if (current?.key === key) current.pending = undefined
        })
      }
    }
    const filtered = entry.canvas ?? acc
    const amount = Math.max(0, Math.min(1, layer.opacity))
    if (filtered === acc && amount >= 1 && !layer.mask) return acc
    return blendEffect(acc, filtered, layer)
  }

  const blendEffect = (acc: HTMLCanvasElement, filtered: HTMLCanvasElement, layer: Layer): HTMLCanvasElement => {
    const amount = Math.max(0, Math.min(1, layer.opacity))
    if (filtered === acc && amount >= 1 && !layer.mask) return acc
    const cov = coverage(acc, layer.mask, amount)
    const t1 = copy(acc)
    const a = context(t1)
    a.globalCompositeOperation = 'destination-out'
    a.drawImage(cov, 0, 0)
    const t2 = copy(filtered)
    const b = context(t2)
    b.globalCompositeOperation = 'destination-in'
    b.drawImage(cov, 0, 0)
    const out = canvas(width, height)
    const o = context(out)
    o.drawImage(t1, 0, 0)
    o.globalCompositeOperation = layer.blend === 'normal' ? 'lighter' : op(layer.blend)
    o.drawImage(t2, 0, 0)
    return out
  }

  const drawGradient = (acc: HTMLCanvasElement, layer: Layer): void => {
    const value = layer.gradientValue
    if (!value) return
    const key = JSON.stringify(value)
    let entry = gradientCache.get(layer.id)
    if (!entry || entry.key !== key || entry.canvas.width !== width || entry.canvas.height !== height) {
      const out = canvas(width, height)
      renderGradient(out, value.gradient, value.style, value.params, width, height)
      entry = { key, canvas: out }
      gradientCache.set(layer.id, entry)
    }
    const masked = maskLayer(entry.canvas, layer, width, height)
    const target = context(acc)
    target.globalAlpha = Math.max(0, Math.min(1, layer.opacity))
    target.globalCompositeOperation = op(layer.blend)
    target.drawImage(masked, 0, 0)
    target.globalAlpha = 1
    target.globalCompositeOperation = 'source-over'
  }

  const walk = (nodes: Layer[], acc: HTMLCanvasElement): HTMLCanvasElement => {
    for (let i = 0; i < nodes.length; i++) {
      const layer = nodes[i]!
      if (!layer.visible || layer.opacity <= 0) continue
      if (layer.kind === 'modifier' || layer.kind === 'effect' || layer.kind === 'gradientMap') {
        const below = nodes.slice(0, i).filter((l) => l.visible)
        const next = applyEffect(acc, layer, below)
        acc = next
      } else if (layer.kind === 'group') {
        const nested = walk(layer.children, canvas(width, height))
        const target = context(acc)
        target.globalAlpha = Math.max(0, Math.min(1, layer.opacity))
        target.globalCompositeOperation = op(layer.blend)
        target.drawImage(nested, 0, 0)
        target.globalAlpha = 1
        target.globalCompositeOperation = 'source-over'
      } else if (layer.kind === 'gradient') {
        drawGradient(acc, layer)
      } else {
        drawRaster(acc, layer)
      }
    }
    return acc
  }

  return walk(layers, result)
}

export type CompositeCache = Map<number, Entry>

/** Export path: waits for every effect and never uses a stale cache entry. */
export async function compositeComplete(
  layers: Layer[],
  width: number,
  height: number,
  runner: EffectRunner,
): Promise<HTMLCanvasElement> {
  const blend = (base: HTMLCanvasElement, filtered: HTMLCanvasElement, layer: Layer): HTMLCanvasElement => {
    const amount = Math.max(0, Math.min(1, layer.opacity))
    if (amount >= 1 && !layer.mask && layer.blend === 'normal') return filtered
    const cov = coverage(base, layer.mask, amount)
    const t1 = copy(base)
    const a = context(t1)
    a.globalCompositeOperation = 'destination-out'
    a.drawImage(cov, 0, 0)
    const t2 = copy(filtered)
    const b = context(t2)
    b.globalCompositeOperation = 'destination-in'
    b.drawImage(cov, 0, 0)
    const out = canvas(width, height)
    const o = context(out)
    o.drawImage(t1, 0, 0)
    o.globalCompositeOperation = layer.blend === 'normal' ? 'lighter' : op(layer.blend)
    o.drawImage(t2, 0, 0)
    return out
  }
  const draw = (acc: HTMLCanvasElement, layer: Layer): void => {
    if (layer.kind === 'gradient') {
      if (!layer.gradientValue) return
      const rendered = canvas(width, height)
      renderGradient(rendered, layer.gradientValue.gradient, layer.gradientValue.style, layer.gradientValue.params, width, height)
      const masked = maskLayer(rendered, layer, width, height)
      const g = context(acc)
      g.globalAlpha = Math.max(0, Math.min(1, layer.opacity))
      g.globalCompositeOperation = op(layer.blend)
      g.drawImage(masked, 0, 0)
      g.globalAlpha = 1
      g.globalCompositeOperation = 'source-over'
      return
    }
    const source = canvas(width, height)
    if (layer.kind === 'group') return
    context(source).drawImage(layer.canvas, layer.x, layer.y)
    const masked = maskLayer(source, layer, width, height)
    const g = context(acc)
    g.globalAlpha = Math.max(0, Math.min(1, layer.opacity))
    g.globalCompositeOperation = op(layer.blend)
    g.drawImage(masked, 0, 0)
    g.globalAlpha = 1
    g.globalCompositeOperation = 'source-over'
  }
  const walk = async (nodes: Layer[]): Promise<HTMLCanvasElement> => {
    let acc = canvas(width, height)
    for (let i = 0; i < nodes.length; i++) {
      const layer = nodes[i]!
      if (!layer.visible || layer.opacity <= 0) continue
      if (layer.kind === 'group') {
        const nested = await walk(layer.children)
        const g = context(acc)
        g.globalAlpha = Math.max(0, Math.min(1, layer.opacity))
        g.globalCompositeOperation = op(layer.blend)
        g.drawImage(nested, 0, 0)
        g.globalAlpha = 1
        g.globalCompositeOperation = 'source-over'
      } else if (layer.kind === 'gradientMap' && layer.gradientValue) {
        const image = context(acc).getImageData(0, 0, width, height)
        const mapped = applyGradientMap(image, layer.gradientValue.gradient, { reverse: layer.gradientValue.params.reverse })
        const filtered = canvas(width, height)
        context(filtered).putImageData(mapped, 0, 0)
        acc = blend(acc, filtered, layer)
      } else if (layer.kind === 'modifier' || layer.kind === 'effect') {
        const filter = filterFor(layer)
        if (filter) acc = blend(acc, await runner(copy(acc), filter), layer)
      } else {
        draw(acc, layer)
      }
    }
    return acc
  }
  return walk(layers)
}

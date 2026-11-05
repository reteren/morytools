// Undoable operations on the document. Pixel edits keep a copy of the layer
// before and after; operations on the layer stack (merge, flatten, rotate…)
// build new Layer objects and keep the old ones, so undo is a swap of lists.

import type { History } from '../../../lib/history'
import { compositeOp, ctx2d, EditorDoc, Layer, newCanvas, restore, snapshot, type Blend, type PixelSnapshot } from './doc.svelte'
import type { Mask } from './mask'

interface DocState {
  width: number
  height: number
  layers: Layer[]
  active: number
  picked: number[]
  selection: Mask | null
}

function capture(doc: EditorDoc): DocState {
  return { width: doc.width, height: doc.height, layers: [...doc.layers], active: doc.active, picked: [...doc.picked], selection: doc.selection }
}

function apply(doc: EditorDoc, s: DocState): void {
  doc.width = s.width
  doc.height = s.height
  doc.layers = [...s.layers]
  doc.active = Math.min(s.active, s.layers.length - 1)
  doc.picked = [...s.picked]
  doc.reconcilePicked()
  doc.selection = s.selection
  for (const l of s.layers) l.touch()
  doc.changed()
}

/** Runs `mutate` (which may replace layers, the size, the selection) as one undo step. */
export function docEdit(doc: EditorDoc, history: History, mutate: () => void): void {
  const before = capture(doc)
  mutate()
  doc.reconcilePicked()
  const after = capture(doc)
  let first = true
  history.execute({
    do: () => {
      if (first) {
        first = false
        doc.changed()
        return
      }
      apply(doc, after)
    },
    undo: () => apply(doc, before),
  })
}

/** Starts a pixel edit that runs over many events (a retouch stroke); finish with `endPixelEdit`. */
export function startPixelEdit(layer: Layer): PixelSnapshot {
  return snapshot(layer)
}

/** One undo step from the copy `startPixelEdit` took to the layer as it is now. */
export function endPixelEdit(doc: EditorDoc, history: History, before: PixelSnapshot): void {
  const layer = before.layer
  layer.touch()
  const after = snapshot(layer)
  let first = true
  history.execute({
    do: () => {
      if (first) {
        first = false
        doc.changed()
        return
      }
      restore(after)
      doc.changed()
    },
    undo: () => {
      restore(before)
      doc.changed()
    },
  })
}

/** Runs `paint` on a layer's pixels as one undo step. */
export function pixelEdit(doc: EditorDoc, history: History, layer: Layer, paint: () => void): void {
  const before = startPixelEdit(layer)
  paint()
  endPixelEdit(doc, history, before)
}

/** A layer property (opacity, blend, name…). Same key in a row: one step (a slider drag). */
export function setLayerProp<K extends 'opacity' | 'blend' | 'visible' | 'name' | 'locked'>(
  doc: EditorDoc,
  history: History,
  layer: Layer,
  prop: K,
  value: Layer[K],
  coalesce = true,
): void {
  const before = layer[prop]
  if (before === value) return
  history.execute({
    key: coalesce ? `${layer.id}:${prop}` : undefined,
    do: () => {
      layer[prop] = value
      doc.changed()
    },
    undo: () => {
      layer[prop] = before
      doc.changed()
    },
  })
}

export function moveLayerBy(doc: EditorDoc, history: History, layer: Layer, dx: number, dy: number, key?: string): void {
  if (dx === 0 && dy === 0) return
  const x0 = layer.x
  const y0 = layer.y
  const x1 = x0 + dx
  const y1 = y0 + dy
  history.execute({
    key,
    do: () => {
      layer.x = x1
      layer.y = y1
      doc.changed()
    },
    undo: () => {
      layer.x = x0
      layer.y = y0
      doc.changed()
    },
  })
}

/** Move a selection of layers as a single reversible command. */
export function moveLayersBy(doc: EditorDoc, history: History, layers: Layer[], dx: number, dy: number, key?: string): void {
  if ((dx === 0 && dy === 0) || layers.length === 0) return
  const positions = [...new Set(layers)].map((layer) => ({ layer, x: layer.x, y: layer.y }))
  history.execute({
    key,
    do: () => {
      for (const { layer, x, y } of positions) { layer.x = x + dx; layer.y = y + dy }
      doc.changed()
    },
    undo: () => {
      for (const { layer, x, y } of positions) { layer.x = x; layer.y = y }
      doc.changed()
    },
  })
}

export function setSelection(doc: EditorDoc, history: History, mask: Mask | null): void {
  const before = doc.selection
  if (before === mask) return
  history.execute({
    do: () => {
      doc.selection = mask
      doc.rev++
    },
    undo: () => {
      doc.selection = before
      doc.rev++
    },
  })
}

// ---- layer stack ------------------------------------------------------------

export function uniqueName(doc: EditorDoc, base: string): string {
  const names = new Set(doc.layers.map((l) => l.name))
  for (let i = 1; ; i++) {
    const n = `${base} ${i}`
    if (!names.has(n)) return n
  }
}

/** `deselect`: the selection goes in the same undo step (a paste, as in Photoshop). */
export function addLayer(doc: EditorDoc, history: History, layer: Layer, at = doc.active + 1, deselect = false): void {
  docEdit(doc, history, () => {
    const i = Math.max(0, Math.min(doc.layers.length, at))
    doc.layers.splice(i, 0, layer)
    doc.active = i
    doc.picked = [layer.id]
    if (deselect) doc.selection = null
  })
}

/** Groups the picked top-level layers, preserving their stack order. */
export function groupPicked(doc: EditorDoc, history: History, name: string): void {
  const ids = new Set(doc.picked)
  const picked = doc.layers.filter((l) => ids.has(l.id))
  if (picked.length === 0) return
  docEdit(doc, history, () => {
    const first = doc.layers.findIndex((l) => ids.has(l.id))
    doc.layers = doc.layers.filter((l) => !ids.has(l.id))
    const group = Layer.group(name)
    group.children = picked
    doc.layers.splice(Math.max(0, first), 0, group)
    doc.active = Math.max(0, first)
    doc.picked = [group.id]
  })
}

export function ungroupPicked(doc: EditorDoc, history: History): void {
  const groups = doc.layers.filter((l) => doc.picked.includes(l.id) && l.kind === 'group')
  if (groups.length === 0) return
  docEdit(doc, history, () => {
    const ids = new Set(groups.map((g) => g.id))
    const next: Layer[] = []
    for (const layer of doc.layers) {
      if (ids.has(layer.id)) next.push(...layer.children)
      else next.push(layer)
    }
    doc.layers = next
    doc.active = Math.min(doc.active, Math.max(0, next.length - 1))
    doc.picked = groups.flatMap((g) => g.children.map((l) => l.id))
  })
}

export function addFillLayer(doc: EditorDoc, history: History, name: string, color: string): void {
  addLayer(doc, history, Layer.fill(name, doc.width, doc.height, color))
}

export function deleteLayer(doc: EditorDoc, history: History, index = doc.active): void {
  if (doc.layers.length <= 1) return
  docEdit(doc, history, () => {
    doc.layers.splice(index, 1)
    doc.active = Math.max(0, Math.min(index - 1, doc.layers.length - 1))
    doc.picked = [doc.layers[doc.active]!.id]
  })
}

export function moveLayer(doc: EditorDoc, history: History, from: number, to: number): void {
  if (to < 0 || to >= doc.layers.length || from === to) return
  docEdit(doc, history, () => {
    const [l] = doc.layers.splice(from, 1)
    if (l) doc.layers.splice(to, 0, l)
    doc.active = to
  })
}

export function deleteLayersById(doc: EditorDoc, history: History, ids: number[], blankName: string): void {
  const chosen = new Set(ids)
  if (!doc.layers.some((layer) => chosen.has(layer.id))) return
  docEdit(doc, history, () => {
    doc.layers = doc.layers.filter((layer) => !chosen.has(layer.id))
    if (doc.layers.length === 0) doc.layers = [new Layer(uniqueName(doc, blankName), doc.width, doc.height)]
    doc.active = Math.min(doc.active, doc.layers.length - 1)
    doc.picked = [doc.layers[doc.active]!.id]
  })
}

export function duplicateLayersById(doc: EditorDoc, history: History, ids: number[], copyName: (name: string) => string): void {
  const chosen = new Set(ids)
  if (!doc.layers.some((layer) => chosen.has(layer.id))) return
  docEdit(doc, history, () => {
    const next: Layer[] = []
    const copies: Layer[] = []
    for (const layer of doc.layers) {
      next.push(layer)
      if (chosen.has(layer.id)) {
        const copy = layer.clone(copyName(layer.name))
        next.push(copy)
        copies.push(copy)
      }
    }
    doc.layers = next
    doc.active = doc.layers.indexOf(copies.at(-1)!)
    doc.picked = copies.map((layer) => layer.id)
  })
}

/** What a merge reads from a layer. */
interface MergeSource {
  canvas: HTMLCanvasElement
  x: number
  y: number
  width: number
  height: number
  opacity: number
  blend: Blend
}

/** Sources flattened in order onto a canvas that covers all of them (pixels off the canvas survive a merge). */
function mergeLayers(pool: MergeSource[], name: string): Layer {
  const x0 = Math.min(...pool.map((l) => l.x))
  const y0 = Math.min(...pool.map((l) => l.y))
  const x1 = Math.max(...pool.map((l) => l.x + l.width))
  const y1 = Math.max(...pool.map((l) => l.y + l.height))
  const out = new Layer(name, x1 - x0, y1 - y0, x0, y0)
  const g = out.ctx
  for (const l of pool) {
    g.globalAlpha = l.opacity
    g.globalCompositeOperation = compositeOp(l.blend)
    g.drawImage(l.canvas, l.x - x0, l.y - y0)
  }
  g.globalAlpha = 1
  g.globalCompositeOperation = 'source-over'
  return out
}

function source(l: Layer, opacity = l.opacity, blend: Blend = l.blend): MergeSource {
  return { canvas: l.canvas, x: l.x, y: l.y, width: l.width, height: l.height, opacity, blend }
}

export function mergeDown(doc: EditorDoc, history: History): void {
  const i = doc.active
  const top = doc.layers[i]
  const below = doc.layers[i - 1]
  if (!top || !below) return
  // The lower layer keeps its own opacity and mode on the result, as in Photoshop.
  const pool = top.visible ? [source(below, 1, 'normal'), source(top)] : [source(below, 1, 'normal')]
  const merged = mergeLayers(pool, below.name)
  merged.opacity = below.opacity
  merged.blend = below.blend
  merged.visible = below.visible
  docEdit(doc, history, () => {
    doc.layers.splice(i - 1, 2, merged)
    doc.active = i - 1
    doc.picked = [merged.id]
  })
}

export function mergeVisible(doc: EditorDoc, history: History): void {
  const visible = doc.layers.filter((l) => l.visible)
  if (visible.length < 2) return
  const merged = mergeLayers(
    visible.map((l) => source(l)),
    visible[0]!.name,
  )
  docEdit(doc, history, () => {
    const at = doc.layers.indexOf(visible[0]!)
    doc.layers = doc.layers.filter((l) => !l.visible)
    doc.layers.splice(Math.min(at, doc.layers.length), 0, merged)
    doc.active = doc.layers.indexOf(merged)
    doc.picked = [merged.id]
  })
}

/** Flatten picked layers in stack order and insert the result at the highest picked position. */
export function mergeLayersById(doc: EditorDoc, history: History, ids: number[]): void {
  const chosen = new Set(ids)
  const selected = doc.layers.filter((layer) => chosen.has(layer.id))
  if (selected.length < 2) return
  const visible = selected.filter((layer) => layer.visible)
  const top = selected.at(-1)!
  const merged = visible.length > 0 && selected.every((layer) => layer.kind === 'raster')
    ? mergeLayers(visible.map((layer) => source(layer)), top.name)
    : new Layer(top.name, doc.width, doc.height)
  if (selected.some((layer) => layer.kind !== 'raster')) merged.ctx.drawImage(doc.composite(selected), 0, 0)
  merged.visible = visible.length > 0
  docEdit(doc, history, () => {
    const topIndex = doc.layers.indexOf(top)
    const insertion = doc.layers.slice(0, topIndex).filter((layer) => !chosen.has(layer.id)).length
    doc.layers = doc.layers.filter((layer) => !chosen.has(layer.id))
    doc.layers.splice(insertion, 0, merged)
    doc.active = insertion
    doc.picked = [merged.id]
  })
}

export function flatten(doc: EditorDoc, history: History, name: string, background: string | null): void {
  const comp = doc.composite()
  const out = new Layer(name, doc.width, doc.height)
  if (background) {
    out.ctx.fillStyle = background
    out.ctx.fillRect(0, 0, doc.width, doc.height)
  }
  out.ctx.drawImage(comp, 0, 0)
  docEdit(doc, history, () => {
    doc.layers = [out]
    doc.active = 0
    doc.picked = [out.id]
  })
}

// ---- whole image --------------------------------------------------------------

/** Every layer through `transform` into new layers; the document becomes `width × height`. */
function transformAll(
  doc: EditorDoc,
  history: History,
  width: number,
  height: number,
  transform: (l: Layer) => Layer,
  selection: Mask | null = null,
): void {
  const old = [...doc.layers]
  const next = old.map(transform)
  const picked = new Set(doc.picked)
  docEdit(doc, history, () => {
    doc.width = width
    doc.height = height
    doc.layers = next
    doc.picked = next.filter((_, index) => picked.has(old[index]!.id)).map((layer) => layer.id)
    doc.selection = selection
  })
}

function rebuilt(l: Layer, canvas: HTMLCanvasElement, x: number, y: number): Layer {
  const n = new Layer(l.name, canvas.width, canvas.height, x, y)
  n.ctx.drawImage(canvas, 0, 0)
  n.visible = l.visible
  n.opacity = l.opacity
  n.blend = l.blend
  n.locked = l.locked
  return n
}

export function rotate(doc: EditorDoc, history: History, quarterTurns: 1 | 2 | 3): void {
  const W = doc.width
  const H = doc.height
  const swap = quarterTurns !== 2
  transformAll(doc, history, swap ? H : W, swap ? W : H, (l) => {
    const c = newCanvas(swap ? l.height : l.width, swap ? l.width : l.height)
    const g = ctx2d(c)
    g.translate(c.width / 2, c.height / 2)
    g.rotate((quarterTurns * Math.PI) / 2)
    g.drawImage(l.canvas, -l.width / 2, -l.height / 2)
    // Where the layer's rect lands after turning the document.
    let x = l.x
    let y = l.y
    if (quarterTurns === 1) [x, y] = [H - (l.y + l.height), l.x]
    else if (quarterTurns === 2) [x, y] = [W - (l.x + l.width), H - (l.y + l.height)]
    else [x, y] = [l.y, W - (l.x + l.width)]
    return rebuilt(l, c, x, y)
  })
}

export function flip(doc: EditorDoc, history: History, horizontal: boolean): void {
  const W = doc.width
  const H = doc.height
  transformAll(doc, history, W, H, (l) => {
    const c = newCanvas(l.width, l.height)
    const g = ctx2d(c)
    if (horizontal) {
      g.translate(l.width, 0)
      g.scale(-1, 1)
    } else {
      g.translate(0, l.height)
      g.scale(1, -1)
    }
    g.drawImage(l.canvas, 0, 0)
    return rebuilt(l, c, horizontal ? W - (l.x + l.width) : l.x, horizontal ? l.y : H - (l.y + l.height))
  })
}

/** Image size: every layer scaled with it. */
export function resizeImage(doc: EditorDoc, history: History, width: number, height: number, smooth: boolean): void {
  const sx = width / doc.width
  const sy = height / doc.height
  transformAll(doc, history, width, height, (l) => {
    const c = newCanvas(Math.max(1, Math.round(l.width * sx)), Math.max(1, Math.round(l.height * sy)))
    const g = ctx2d(c)
    g.imageSmoothingEnabled = smooth
    g.imageSmoothingQuality = 'high'
    g.drawImage(l.canvas, 0, 0, c.width, c.height)
    return rebuilt(l, c, Math.round(l.x * sx), Math.round(l.y * sy))
  })
}

/** Canvas size / crop: the document grows or shrinks around `anchor`; layers keep their pixels. */
export function resizeCanvas(doc: EditorDoc, history: History, width: number, height: number, offsetX: number, offsetY: number): void {
  transformAll(doc, history, width, height, (l) => rebuilt(l, l.canvas, l.x + offsetX, l.y + offsetY))
}

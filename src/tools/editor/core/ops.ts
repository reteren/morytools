// Undoable operations on the document. Pixel edits keep a copy of the layer
// before and after; operations on the layer stack (merge, flatten, rotate…)
// build new Layer objects and keep the old ones, so undo is a swap of lists.

import type { History } from '../../../lib/history'
import { drawBlended } from './blend'
import { compositeComplete, type Runners } from './composite'
import { ctx2d, EditorDoc, Layer, newCanvas, restore, snapshot, type Blend, type PixelSnapshot } from './doc.svelte'
import type { Mask } from './mask'
import { boxQuad, docQuadOf, instances, layersBounds, makeContents, mapSmart, placedLayer, relocated, remapQuad, type SmartContents } from './smart'
import { mapText } from './text'

interface DocState {
  width: number
  height: number
  layers: Layer[]
  /**
   * Every group's children as they were. Moving a layer into, out of or inside
   * a group edits those lists in place, so undo must put them back too
   * (author, 2026-11-05: History jumps broke groups).
   */
  groups: Map<Layer, Layer[]>
  activeId: number | null
  picked: number[]
  selection: Mask | null
}

function capture(doc: EditorDoc): DocState {
  const groups = new Map<Layer, Layer[]>()
  const visit = (layers: Layer[]): void => {
    for (const l of layers) if (l.kind === 'group') { groups.set(l, [...l.children]); visit(l.children) }
  }
  visit(doc.layers)
  return { width: doc.width, height: doc.height, layers: [...doc.layers], groups, activeId: doc.activeId, picked: [...doc.picked], selection: doc.selection }
}

function apply(doc: EditorDoc, s: DocState): void {
  doc.width = s.width
  doc.height = s.height
  for (const [group, children] of s.groups) group.children = [...children]
  doc.layers = [...s.layers]
  doc.activeId = s.activeId
  doc.picked = [...s.picked]
  doc.reconcilePicked()
  doc.selection = s.selection
  for (const l of s.layers) l.touch()
  doc.changed()
}

/**
 * Runs `mutate` (which may replace layers, the size, the selection) as one undo step.
 * Same `key` in a row: still one step (a shape edited after it was drawn).
 */
export function docEdit(doc: EditorDoc, history: History, mutate: () => void, key?: string): void {
  const before = capture(doc)
  mutate()
  doc.reconcilePicked()
  const after = capture(doc)
  let first = true
  history.execute({
    key,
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
  // A gradient layer is drawn from its parameters: moving it moves its centre.
  const centre = (layer: Layer) => layer.gradientValue?.params.center ?? { x: doc.width / 2, y: doc.height / 2 }
  const positions = [...new Set(layers)].map((layer) => ({ layer, x: layer.x, y: layer.y, c: layer.kind === 'gradient' && layer.gradientValue ? centre(layer) : null }))
  const place = (k: number) => {
    for (const { layer, x, y, c } of positions) {
      layer.x = x + dx * k
      layer.y = y + dy * k
      if (c && layer.gradientValue) {
        layer.gradientValue = { ...layer.gradientValue, params: { ...layer.gradientValue.params, center: { x: c.x + dx * k, y: c.y + dy * k } } }
        layer.touch()
      }
    }
    doc.changed()
  }
  history.execute({ key, do: () => place(1), undo: () => place(0) })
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
  const names = new Set(doc.walk().map((l) => l.name))
  for (let i = 1; ; i++) {
    const n = `${base} ${i}`
    if (!names.has(n)) return n
  }
}

/**
 * `selection`, in the same undo step: null drops it (a paste, as in Photoshop),
 * a mask replaces it (a new shape), undefined keeps it.
 */
export function addLayer(doc: EditorDoc, history: History, layer: Layer, at?: number, selection?: Mask | null, key?: string): void {
  docEdit(doc, history, () => {
    const active = doc.layer
    const siblings = active ? doc.siblings(active) : doc.layers
    const i = at ?? (active ? siblings.indexOf(active) + 1 : siblings.length)
    siblings.splice(Math.max(0, Math.min(siblings.length, i)), 0, layer)
    doc.activeId = layer.id
    doc.picked = [layer.id]
    if (selection !== undefined) doc.selection = selection
  }, key)
}

/** Groups the picked top-level layers, preserving their stack order. */
export function groupPicked(doc: EditorDoc, history: History, name: string): void {
  const ids = new Set(doc.picked)
  const active = doc.layer
  const siblings = active ? doc.siblings(active) : doc.layers
  const picked = siblings.filter((l) => ids.has(l.id))
  if (picked.length === 0) return
  docEdit(doc, history, () => {
    const first = siblings.findIndex((l) => ids.has(l.id))
    const remaining = siblings.filter((l) => !ids.has(l.id))
    const group = Layer.group(name)
    group.children = picked
    remaining.splice(Math.max(0, first), 0, group)
    if (siblings === doc.layers) doc.layers = remaining
    else {
      const parent = active ? doc.parentOf(active) : null
      if (parent) parent.children = remaining
    }
    doc.activeId = group.id
    doc.picked = [group.id]
  })
}

export function ungroupPicked(doc: EditorDoc, history: History): void {
  const groups = doc.walk().filter((l) => doc.picked.includes(l.id) && l.kind === 'group')
  if (groups.length === 0) return
  docEdit(doc, history, () => {
    for (const group of groups) {
      const siblings = doc.siblings(group)
      const i = siblings.indexOf(group)
      siblings.splice(i, 1, ...group.children)
    }
    doc.picked = groups.flatMap((g) => g.children.map((l) => l.id))
  })
}

export function addFillLayer(doc: EditorDoc, history: History, name: string, color: string): void {
  addLayer(doc, history, Layer.fill(name, doc.width, doc.height, color))
}

/** Change a fill colour as one undoable property edit. */
export function setFillColor(doc: EditorDoc, history: History, layer: Layer, color: string): void {
  const before = layer.fillColor
  if (before === color) return
  history.execute({
    do: () => { layer.fillColor = color; layer.touch(); doc.changed() },
    undo: () => { layer.fillColor = before; layer.touch(); doc.changed() },
  })
}

/** Remove a specific layer, retaining the current tree selection where possible. */
export function removeLayerById(doc: EditorDoc, history: History, id: number): void {
  const target = doc.find(id)
  if (!target) return
  deleteLayer(doc, history, undefined, target)
}

export function deleteLayer(doc: EditorDoc, history: History, index?: number, explicit?: Layer): void {
  const target = explicit ?? (index === undefined ? doc.layer : doc.layers[index])
  if (!target) return
  docEdit(doc, history, () => {
    const siblings = doc.siblings(target)
    const i = siblings.indexOf(target)
    siblings.splice(i, 1)
    const replacement = siblings[Math.max(0, i - 1)] ?? doc.walk().find((l) => l !== target)
    doc.activeId = replacement?.id ?? null
    doc.picked = replacement ? [replacement.id] : []
  })
}

export function moveLayer(doc: EditorDoc, history: History, from: number, to: number): void {
  const active = doc.layer
  const siblings = active ? doc.siblings(active) : doc.layers
  if (to < 0 || to >= siblings.length || from === to) return
  docEdit(doc, history, () => {
    const [l] = siblings.splice(from, 1)
    if (l) siblings.splice(to, 0, l)
    doc.activeId = l?.id ?? doc.activeId
  })
}

/**
 * Puts `layer` into `parent` (null: the top level) so that it ends up at
 * `index` of that list counted before the move, bottom first: inserting into
 * the list it already is in accounts for the gap it leaves.
 */
export function moveLayerToParent(doc: EditorDoc, history: History, layer: Layer, parent: Layer | null, index: number): void {
  if (parent === layer) return
  const contains = (root: Layer, id: number): boolean => root.children.some((child) => child.id === id || (child.kind === 'group' && contains(child, id)))
  if (parent && layer.kind === 'group' && contains(layer, parent.id)) return
  const from = doc.siblings(layer)
  const to = parent?.children ?? doc.layers
  const old = from.indexOf(layer)
  let at = Math.max(0, Math.min(index, to.length))
  if (from === to && old >= 0 && old < at) at--
  if (from === to && old === at) return
  docEdit(doc, history, () => {
    if (old >= 0) from.splice(old, 1)
    to.splice(Math.max(0, Math.min(at, to.length)), 0, layer)
    doc.activeId = layer.id
    doc.picked = [layer.id]
  })
}

export function deleteLayersById(doc: EditorDoc, history: History, ids: number[], blankName: string): void {
  const chosen = new Set(ids)
  if (!doc.walk().some((layer) => chosen.has(layer.id))) return
  docEdit(doc, history, () => {
    const remove = (layers: Layer[]): void => { for (const layer of [...layers]) { if (chosen.has(layer.id)) layers.splice(layers.indexOf(layer), 1); else if (layer.kind === 'group') remove(layer.children) } }
    remove(doc.layers)
    if (doc.layers.length === 0) doc.layers = [new Layer(uniqueName(doc, blankName), doc.width, doc.height)]
    doc.activeId = doc.walk()[0]?.id ?? null
    doc.picked = doc.activeId === null ? [] : [doc.activeId]
  })
}

export function duplicateLayersById(doc: EditorDoc, history: History, ids: number[], copyName: (name: string) => string): void {
  const chosen = new Set(ids)
  if (!doc.walk().some((layer) => chosen.has(layer.id))) return
  docEdit(doc, history, () => {
    const copies: Layer[] = []
    // Copies sit right above their originals, inside the same group.
    const cloneIn = (layers: Layer[]): Layer[] => {
      const next: Layer[] = []
      for (const layer of layers) {
        if (layer.kind === 'group' && !chosen.has(layer.id)) layer.children = cloneIn(layer.children)
        next.push(layer)
        if (chosen.has(layer.id)) { const copy = layer.clone(copyName(layer.name)); next.push(copy); copies.push(copy) }
      }
      return next
    }
    doc.layers = cloneIn(doc.layers)
    doc.activeId = copies.at(-1)?.id ?? doc.activeId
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
  for (const l of pool) drawBlended(g, l.canvas, l.x - x0, l.y - y0, l.blend, l.opacity)
  return out
}

function source(l: Layer, opacity = l.opacity, blend: Blend = l.blend): MergeSource {
  return { canvas: l.canvas, x: l.x, y: l.y, width: l.width, height: l.height, opacity, blend }
}

/** The layer under the active one, in the same group. */
export function layerBelow(doc: EditorDoc): Layer | null {
  const top = doc.layer
  if (!top) return null
  const siblings = doc.siblings(top)
  return siblings[siblings.indexOf(top) - 1] ?? null
}

/**
 * Ctrl+E. `picture`: the two layers composited already (document-sized), when a layer style
 * had to be drawn by Rust first (D-093); without it they are merged here.
 */
export function mergeDown(doc: EditorDoc, history: History, picture?: HTMLCanvasElement): void {
  const top = doc.layer
  if (!top) return
  const siblings = doc.siblings(top)
  const i = siblings.indexOf(top)
  const below = siblings[i - 1]
  if (!top || !below) return
  // The lower layer keeps its own opacity and mode on the result, as in Photoshop.
  const pool = top.visible ? [source(below, 1, 'normal'), source(top)] : [source(below, 1, 'normal')]
  const merged = picture ? new Layer(below.name, doc.width, doc.height) : mergeLayers(pool, below.name)
  if (picture) merged.ctx.drawImage(picture, 0, 0)
  merged.opacity = below.opacity
  merged.blend = below.blend
  merged.visible = below.visible
  docEdit(doc, history, () => {
    siblings.splice(i - 1, 2, merged)
    doc.activeId = merged.id
    doc.picked = [merged.id]
  })
}

export function mergeVisible(doc: EditorDoc, history: History, picture?: HTMLCanvasElement): void {
  const visible = doc.layers.filter((l) => l.visible)
  if (visible.length < 2) return
  const merged = picture
    ? new Layer(visible[0]!.name, doc.width, doc.height)
    : mergeLayers(
        visible.map((l) => source(l)),
        visible[0]!.name,
      )
  if (picture) merged.ctx.drawImage(picture, 0, 0)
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
  const selected = doc.walk().filter((layer) => chosen.has(layer.id))
  if (selected.length < 2) return
  const visible = selected.filter((layer) => layer.visible)
  const top = selected.at(-1)!
  const merged = visible.length > 0 && selected.every((layer) => layer.kind === 'raster')
    ? mergeLayers(visible.map((layer) => source(layer)), top.name)
    : new Layer(top.name, doc.width, doc.height)
  if (selected.some((layer) => layer.kind !== 'raster')) merged.ctx.drawImage(doc.composite(selected), 0, 0)
  merged.visible = visible.length > 0
  docEdit(doc, history, () => {
    const siblings = doc.siblings(top)
    const topIndex = siblings.indexOf(top)
    const insertion = siblings.slice(0, topIndex).filter((layer) => !chosen.has(layer.id)).length
    for (const layer of [...siblings]) if (chosen.has(layer.id)) siblings.splice(siblings.indexOf(layer), 1)
    siblings.splice(insertion, 0, merged)
    doc.activeId = merged.id
    doc.picked = [merged.id]
  })
}

export function flatten(doc: EditorDoc, history: History, name: string, background: string | null, picture?: HTMLCanvasElement): void {
  const comp = picture ?? doc.composite()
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
  const active = old.findIndex((layer) => layer.id === doc.activeId)
  docEdit(doc, history, () => {
    doc.width = width
    doc.height = height
    doc.layers = next
    // The new layers have new ids: the active one stays active.
    if (active >= 0) doc.activeId = next[active]!.id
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
  n.style = l.style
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
    if (l.smart) return mapSmart(l, { a: sx, b: 0, c: 0, d: sy, e: 0, f: 0 })
    if (l.text) return mapText(l, { a: sx, b: 0, c: 0, d: sy, e: 0, f: 0 })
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
  transformAll(doc, history, width, height, (l) => {
    if (!l.smart && !l.text) return rebuilt(l, l.canvas, l.x + offsetX, l.y + offsetY)
    // The placement is relative to the layer: moving the layer moves it.
    const n = l.clone(l.name)
    n.x += offsetX
    n.y += offsetY
    return n
  })
}

/**
 * Bakes an effect, modifier or gradient map (author, 2026-11-05): its settings
 * are frozen and it becomes a picture of where it acts, a white document-sized
 * sheet (its eraser mask folded in), which the eraser, the move tool and free
 * transform then edit like any layer. It keeps filtering what is below.
 */
export function bakeFilter(doc: EditorDoc, history: History, layer: Layer): void {
  if (layer.baked || !['modifier', 'effect', 'gradientMap'].includes(layer.kind)) return
  const before = snapshot(layer)
  const sheet = newCanvas(doc.width, doc.height)
  const g = ctx2d(sheet)
  g.fillStyle = '#fff'
  g.fillRect(0, 0, doc.width, doc.height)
  if (layer.mask) {
    g.globalCompositeOperation = 'destination-in'
    g.drawImage(layer.mask, 0, 0)
  }
  const bake = () => {
    layer.setCanvas(sheet, 0, 0)
    layer.mask = null
    layer.baked = true
    doc.changed()
  }
  history.execute({
    do: bake,
    undo: () => {
      restore(before)
      layer.baked = false
      layer.touch()
      doc.changed()
    },
  })
}

// ---- smart objects (core/smart.ts) ---------------------------------------------

/** Swaps `from` for `to` where `from` sits in the tree; the active and picked ids follow. */
export function swapLayer(doc: EditorDoc, from: Layer, to: Layer): void {
  const siblings = doc.siblings(from)
  const i = siblings.indexOf(from)
  if (i < 0) return
  siblings.splice(i, 1, to)
  if (doc.activeId === from.id) doc.activeId = to.id
  doc.picked = doc.picked.map((id) => (id === from.id ? to.id : id))
}

/**
 * Layer › Convert to Smart Object: the picked layers (a picked group brings
 * its children) become the contents of one smart object, in the place of the
 * top one, on a canvas just as big as what they cover, their effects included.
 * One layer hands its opacity, blend, visibility and style to the object and
 * goes in at full strength; several keep theirs inside.
 */
export async function convertToSmart(doc: EditorDoc, history: History, runners: Runners, label: string): Promise<Layer | null> {
  const picked = doc.pickedLayers()
  const chosen = new Set(picked)
  const under = (l: Layer): boolean => {
    for (let p = doc.parentOf(l); p; p = doc.parentOf(p)) if (chosen.has(p)) return true
    return false
  }
  const roots = picked.filter((l) => !under(l))
  const top = roots.at(-1)
  if (!top) return null
  const b = layersBounds(roots, doc.width, doc.height)
  if (!b) return null
  const size = { width: b.width, height: b.height }
  const inner = roots.map((l) => relocated(l, -b.x, -b.y, doc, size))
  const props = new Layer(top.name, 1, 1)
  if (inner.length === 1 && inner[0]!.kind !== 'group') {
    const only = inner[0]!
    props.visible = only.visible
    props.opacity = only.opacity
    props.blend = only.blend
    // The style stays on the object, where it can still be edited and reaches
    // past the contents' canvas (author, 2026-12-04: the effects were cut off
    // and the Blending Options were gone).
    props.style = only.style
    only.visible = true
    only.opacity = 1
    only.blend = 'normal'
    only.style = null
  }
  const picture = await compositeComplete(inner, b.width, b.height, runners)
  const n = placedLayer(props, makeContents(inner, b.width, b.height, picture), boxQuad(b.width, b.height, b.x, b.y))
  // Named here: a key pressed while the contents rendered names steps too.
  history.label = label
  docEdit(doc, history, () => {
    swapLayer(doc, top, n)
    for (const l of roots) {
      if (l === top) continue
      const siblings = doc.siblings(l)
      const i = siblings.indexOf(l)
      if (i >= 0) siblings.splice(i, 1)
    }
    doc.activeId = n.id
    doc.picked = [n.id]
  })
  return n
}

/**
 * Layer › Rasterize, Text to Layer: a smart object or a text becomes a plain
 * picture of what it shows (its mask stays).
 */
export function rasterizeLayer(doc: EditorDoc, history: History, layer: Layer): void {
  if (layer.kind !== 'smart' && layer.kind !== 'text') return
  const n = new Layer(layer.name, layer.width, layer.height, layer.x, layer.y)
  n.ctx.drawImage(layer.canvas, 0, 0)
  n.visible = layer.visible
  n.opacity = layer.opacity
  n.blend = layer.blend
  n.locked = layer.locked
  n.style = layer.style
  if (layer.mask) {
    n.mask = newCanvas(layer.mask.width, layer.mask.height)
    ctx2d(n.mask).drawImage(layer.mask, 0, 0)
  }
  docEdit(doc, history, () => swapLayer(doc, layer, n))
}

/**
 * Edited contents back in the document: every smart object showing their id
 * is drawn again from them, keeping its placement (a canvas that grew or
 * shrank inside extends from its top left corner).
 */
export function replaceContents(doc: EditorDoc, history: History, contents: SmartContents): void {
  const old = instances(doc.layers, contents.id)
  if (old.length === 0) return
  const next = old.map((l) => {
    const n = placedLayer(l, contents, remapQuad(docQuadOf(l), l.smart!.contents, contents))
    // The placement stays, so the mask (document coordinates) still fits.
    if (l.mask) {
      n.mask = newCanvas(l.mask.width, l.mask.height)
      ctx2d(n.mask).drawImage(l.mask, 0, 0)
    }
    return n
  })
  docEdit(doc, history, () => old.forEach((l, i) => swapLayer(doc, l, next[i]!)))
}

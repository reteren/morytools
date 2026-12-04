// A document's layers to and from disk: what a project (.mtproj) and a PSD are
// written from and read into, and the Rust runners the exact compositor uses.
// Shared by EditorTool and the Editor self-test (src/lib/selftest-editor.ts),
// so the self-test on a Mac runs the same code the window does.

import * as ipc from '../../../lib/ipc'
import type { ProjectLayer, ProjectManifest } from '../../../lib/types'
import { compositeComplete, type EffectRunner, type Runners, type StyleRunner } from './composite'
import { BLENDS, ctx2d, EditorDoc, Layer, newCanvas, type Blend } from './doc.svelte'
import type { GradientValue } from './gradient'
import { readStyle, styleActive } from './layerstyle'
import { dropPicture, loadPicture, pictureSize } from './picture'
import { boxQuad, makeContents, type SmartContents } from './smart'
import type { Quad } from './transform'
import { readTextPlacement, textParams } from './textplace'
/** Kinds a style can go on (Photoshop's, less groups and live filters). */
export function styleable(l: Layer | undefined | null): l is Layer {
  return !!l && (l.kind === 'raster' || l.kind === 'smart' || l.kind === 'text' || l.kind === 'fill' || l.kind === 'gradient')
}

/**
 * The layer alone as it looks, on a canvas the size of the document: its
 * style, mask and fill opacity drawn in, normal blend, at `opacity`. What a
 * PSD bakes, Ctrl+C copies and Quick Export writes (author, 2026-12-04: the
 * pasted picture comes "with the effects").
 */
export async function layerPicture(l: Layer, d: EditorDoc, opacity = 1): Promise<HTMLCanvasElement> {
  const probe = l.clone(l.name)
  probe.blend = 'normal'
  probe.opacity = opacity
  probe.visible = true
  return compositeComplete([probe], d.width, d.height, runnersOf(d))
}

/** Layers from a manifest and its PNGs (a project or a PSD), bottom first. */
export async function loadLayers(m: ProjectManifest, files: string[]): Promise<Layer[]> {
  let fileIndex = 0
  // Smart object contents by the id the project gave them: copies share one
  // (only the first copy carries the layers); each gets a fresh id here.
  const contentsById = new Map<number, SmartContents>()
  async function loadTree(nodes: ProjectLayer[]): Promise<Layer[]> {
    const layers: Layer[] = []
    for (const meta of nodes) {
    const img = await loadPicture(ipc.fileUrl(files[fileIndex++]!))
    const size = pictureSize(img)
    const l = new Layer(meta.name, size.w, size.h, meta.x, meta.y)
    l.ctx.drawImage(img, 0, 0)
    dropPicture(img)
    if (meta.mask) {
      const maskImage = await loadPicture(ipc.fileUrl(files[fileIndex++]!))
      const m = pictureSize(maskImage)
      l.mask = newCanvas(m.w, m.h)
      ctx2d(l.mask).drawImage(maskImage, 0, 0)
      dropPicture(maskImage)
    }
    l.visible = meta.visible
    l.opacity = meta.opacity
    l.blend = (BLENDS as string[]).includes(meta.blend) ? (meta.blend as Blend) : 'normal'
    l.locked = meta.locked
    if (meta.kind) l.kind = meta.kind as Layer['kind']
    const params = meta.params ?? {}
    if (l.kind === 'fill' && typeof params.fillColor === 'string') l.fillColor = params.fillColor
    if ((l.kind === 'modifier' || l.kind === 'effect') && typeof params.filterKind === 'string') {
      l.filterKind = params.filterKind
      l.filterParams = (params.filterParams as Record<string, number | boolean | string>) ?? {}
    }
    if ((l.kind === 'gradient' || l.kind === 'gradientMap') && params.gradient && typeof params.style === 'string') {
      const { baked: _baked, ...value } = params
      l.gradientValue = value as unknown as GradientValue
    }
    l.baked = params.baked === true && (l.kind === 'modifier' || l.kind === 'effect' || l.kind === 'gradientMap')
    l.style = readStyle(params.style)
    const children = await loadTree(meta.children ?? [])
    if (l.kind === 'smart') {
      const id = Number(params.smartId)
      const w = Math.round(Number(params.width))
      const h = Math.round(Number(params.height))
      let contents = contentsById.get(id)
      if (!contents && children.length > 0 && w > 0 && h > 0) {
        contents = makeContents(children, w, h, await compositeComplete(children, w, h, runnersOf(null)))
        contentsById.set(id, contents)
      }
      const q = params.quad
      const quad = Array.isArray(q) && q.length === 4 && q.every((p) => Number.isFinite(p?.x) && Number.isFinite(p?.y)) ? (q.map((p) => ({ x: Number(p.x), y: Number(p.y) })) as Quad) : null
      if (contents) l.smart = { contents, quad: quad ?? boxQuad(l.width, l.height) }
      else l.kind = 'raster'
    } else if (l.kind === 'text') {
      // The saved pixels stay as they are; the words come back for editing.
      l.text = readTextPlacement(params)
      if (!l.text) l.kind = 'raster'
    } else l.children = children
    layers.push(l)
    }
    return layers
  }
  return loadTree(m.layers)
}

export function canvasBlob(c: HTMLCanvasElement): Promise<Blob> {
  return new Promise((resolve, reject) => c.toBlob((b) => (b ? resolve(b) : reject(new Error('toBlob failed'))), 'image/png'))
}

export async function stageCanvas(c: HTMLCanvasElement, name: string): Promise<string> {
  return ipc.editorPutPng(await canvasBlob(c), name)
}

/** Adapter used by the compositor for asynchronous Rust effects. */
export const runEffect: EffectRunner = async (input, filter, signal) => {
  // Raw RGBA both ways (D-062): a PNG encode and decode per preview cost more
  // than most filters themselves.
  const image = (input.getContext('2d', { willReadFrequently: true }) ?? ctx2d(input)).getImageData(0, 0, input.width, input.height)
  const jobId = ipc.newJobId('editor')
  const cancel = () => void ipc.cancelJob(jobId).catch(() => {})
  signal?.addEventListener('abort', cancel, { once: true })
  try {
    const pixels = await ipc.editorFilterRaw(jobId, image, filter)
    const c = newCanvas(input.width, input.height)
    ctx2d(c).putImageData(new ImageData(pixels, input.width, input.height), 0, 0)
    return c
  } finally {
    signal?.removeEventListener('abort', cancel)
  }
}

/** Layer styles (D-093): Rust draws one styled layer over a region of what is beneath it. */
export const runStyle: StyleRunner = async (req, signal) => {
  const jobId = ipc.newJobId('editor')
  const cancel = () => void ipc.cancelJob(jobId).catch(() => {})
  signal?.addEventListener('abort', cancel, { once: true })
  try {
    return await ipc.editorStyleRaw(jobId, req)
  } finally {
    signal?.removeEventListener('abort', cancel)
  }
}

/** What the exact compositor runs effects and styles with, under `d`'s global light. */
export function runnersOf(d: EditorDoc | null): Runners {
  return { effect: runEffect, style: runStyle, light: d ? $state.snapshot(d.light) : undefined }
}

/**
 * Every layer as a PNG in staging plus the manifest: what a project and a
 * PSD are written from. A project keeps a smart object's contents as its
 * children (once per contents, on the first copy); a PSD gets its picture.
 */
export async function stageLayers(d: EditorDoc, psd = false): Promise<{ manifest: ProjectManifest; files: string[]; masks: Array<string | null> }> {
  const files: string[] = []
  const masks: Array<string | null> = []
  const layers: ProjectLayer[] = []
  const written = new Set<number>()
  async function stageTree(nodes: Layer[]): Promise<ProjectLayer[]> {
    const result: ProjectLayer[] = []
    for (const l of nodes) {
    // PSD keeps no layer styles here (D-093): the layer goes with its effects baked in.
    const bake = psd && styleable(l) && styleActive(l.style)
    if (bake) {
      files.push(await stageCanvas(await layerPicture(l, d), `layer-${l.id}`))
      masks.push(null)
      result.push({ name: l.name, visible: l.visible, opacity: l.opacity, blend: l.blend, x: 0, y: 0, locked: l.locked, file: '', kind: 'raster', params: {}, children: [] })
      continue
    }
    files.push(await stageCanvas(l.canvas, `layer-${l.id}`))
    masks.push(l.mask ? await stageCanvas(l.mask, `mask-${l.id}`) : null)
    const smart = psd ? null : l.smart
    const first = smart !== null && !written.has(smart.contents.id)
    if (smart) written.add(smart.contents.id)
    const children = smart ? (first ? await stageTree(smart.contents.layers) : []) : await stageTree(l.children)
    result.push({
      name: l.name,
      visible: l.visible,
      opacity: l.opacity,
      blend: l.blend,
      x: l.x,
      y: l.y,
      locked: l.locked,
      file: '',
      // PSD keeps a text as its pixels (D-105); the project keeps the words.
      kind: (l.kind === 'smart' && !smart) || (l.kind === 'text' && psd) ? 'raster' : l.kind,
      params: {
        ...(smart ? { smartId: smart.contents.id, width: smart.contents.width, height: smart.contents.height, quad: smart.quad } : {}),
        ...(l.kind === 'fill' ? { fillColor: l.fillColor } : l.kind === 'gradient' || l.kind === 'gradientMap' ? { ...($state.snapshot(l.gradientValue) ?? {}) } : l.kind === 'modifier' || l.kind === 'effect' ? { filterKind: l.filterKind, filterParams: $state.snapshot(l.filterParams) } : {}),
        ...(l.baked ? { baked: true } : {}),
        ...(!psd && l.text ? textParams(l.text) : {}),
        ...(!psd && l.style ? { style: $state.snapshot(l.style) } : {}),
      },
      children,
    })
    }
    return result
  }
  layers.push(...(await stageTree(d.layers)))
  return { manifest: { version: 2, width: d.width, height: d.height, layers, color: d.color, light: $state.snapshot(d.light) }, files, masks }
}

// Layer blending. The 2D canvas draws the sixteen W3C modes itself
// (globalCompositeOperation); Photoshop's other modes (author, 2026-11-15:
// "add the missing blend modes") are computed per pixel: on the GPU by the
// `blend` shader of gpufilters.ts, here on the CPU when WebGL2 is missing.
// The same maths is in crates/mory-tools/src/editor/psd.rs (the merged
// picture of a saved PSD). Colour is mixed as the W3C compositing spec does
// for every mode (https://www.w3.org/TR/compositing-1/#blending): the mixed
// colour where both are opaque, each one alone where the other is not.

import type { Blend, CustomBlend, NativeBlend } from './doc.svelte'
import { blendInto } from './gpufilters'

/** Shader and CPU ids of the custom modes (the same numbers in the GLSL). */
export const CUSTOM_IDS: Record<CustomBlend, number> = {
  dissolve: 1,
  'linear-burn': 2,
  'darker-color': 3,
  'linear-dodge': 4,
  'lighter-color': 5,
  'vivid-light': 6,
  'linear-light': 7,
  'pin-light': 8,
  'hard-mix': 9,
  subtract: 10,
  divide: 11,
}

export function isNative(blend: Blend): blend is NativeBlend {
  return !(blend in CUSTOM_IDS)
}

export function compositeOp(blend: NativeBlend): GlobalCompositeOperation {
  return blend === 'normal' ? 'source-over' : blend
}

/**
 * Draws `src` at (x, y) onto the canvas of `g` with `blend` and `alpha`, as
 * drawImage with a composite operation would. `g` has no transform.
 */
export function drawBlended(g: CanvasRenderingContext2D, src: HTMLCanvasElement, x: number, y: number, blend: Blend, alpha = 1): void {
  if (isNative(blend)) {
    g.globalAlpha = alpha
    g.globalCompositeOperation = compositeOp(blend)
    g.drawImage(src, x, y)
    g.globalAlpha = 1
    g.globalCompositeOperation = 'source-over'
    return
  }
  if (alpha <= 0) return
  const acc = g.canvas as HTMLCanvasElement
  // The source in the target's space, its opacity applied.
  const layer = document.createElement('canvas')
  layer.width = acc.width
  layer.height = acc.height
  const l = layer.getContext('2d')!
  l.globalAlpha = Math.min(1, alpha)
  l.drawImage(src, x, y)
  const id = CUSTOM_IDS[blend]
  if (!blendInto(acc, layer, id)) blendCpu(g, layer, id)
  layer.width = 0
  layer.height = 0
}

/** dissolve's dots: Rust's noise() with its own seed, in [0, 1). */
export function dissolveNoise(x: number, y: number): number {
  let n = (0x64697373 ^ Math.imul(x, 0x9e3779b9) ^ Math.imul(y, 0x85ebca6b)) >>> 0
  n = (n ^ (n >>> 16)) >>> 0
  n = Math.imul(n, 0x7feb352d) >>> 0
  n = (n ^ (n >>> 15)) >>> 0
  n = Math.imul(n, 0x846ca68b) >>> 0
  n = (n ^ (n >>> 16)) >>> 0
  return (n >>> 8) / 16777216
}

function burn(b: number, s: number): number {
  return b >= 1 ? 1 : s <= 0 ? 0 : 1 - Math.min(1, (1 - b) / s)
}

function dodge(b: number, s: number): number {
  return b <= 0 ? 0 : s >= 1 ? 1 : Math.min(1, b / (1 - s))
}

/** One channel of a separable custom mode; backdrop `b`, source `s`, 0..1. */
export function mixChannel(id: number, b: number, s: number): number {
  switch (id) {
    case 2:
      return Math.max(0, b + s - 1)
    case 4:
      return Math.min(1, b + s)
    case 6:
      return s <= 0.5 ? burn(b, 2 * s) : dodge(b, 2 * s - 1)
    case 7:
      return Math.min(1, Math.max(0, b + 2 * s - 1))
    case 8:
      return s <= 0.5 ? Math.min(b, 2 * s) : Math.max(b, 2 * s - 1)
    case 9:
      // On bytes, as Photoshop: white where the two add up to 255 or more.
      return (b + s) * 255 >= 254.5 ? 1 : 0
    case 10:
      return Math.max(0, b - s)
    case 11:
      return s <= 0 ? (b <= 0 ? 0 : 1) : Math.min(1, b / s)
    default:
      return s
  }
}

/** The custom mode `id` on the CPU: `layer` (the target's size) onto `g`'s canvas. */
function blendCpu(g: CanvasRenderingContext2D, layer: HTMLCanvasElement, id: number): void {
  const w = layer.width
  const h = layer.height
  const back = g.getImageData(0, 0, w, h)
  const top = layer.getContext('2d')!.getImageData(0, 0, w, h).data
  const d = back.data
  const cb = [0, 0, 0]
  const cs = [0, 0, 0]
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const i = (y * w + x) * 4
      let as = top[i + 3]! / 255
      if (id === 1) as = as > 0 && dissolveNoise(x, y) < as ? 1 : 0
      if (as <= 0) continue
      const ab = d[i + 3]! / 255
      for (let c = 0; c < 3; c++) {
        cb[c] = d[i + c]! / 255
        cs[c] = top[i + c]! / 255
      }
      let mixed: number[]
      if (id === 3 || id === 5) {
        const sb = cb[0]! + cb[1]! + cb[2]!
        const ss = cs[0]! + cs[1]! + cs[2]!
        mixed = (id === 3 ? ss < sb : ss > sb) ? cs : cb
      } else mixed = cs.map((s, c) => mixChannel(id, cb[c]!, s))
      const a = as + ab * (1 - as)
      for (let c = 0; c < 3; c++) {
        const v = as * (1 - ab) * cs[c]! + as * ab * mixed[c]! + (1 - as) * ab * cb[c]!
        d[i + c] = Math.round((v / a) * 255)
      }
      d[i + 3] = Math.round(a * 255)
    }
  }
  g.putImageData(back, 0, 0)
}

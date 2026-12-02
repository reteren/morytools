// A document's colour space on screen and in exports (3.0.8; author: "ours is
// paler than Photoshop's"). The numbers of a PSD in Adobe RGB (or any
// profile) stay as they are and are blended as they are, like Photoshop does;
// only the finished picture is turned into sRGB, by an SVG filter the canvas
// runs on the GPU: per-channel tables to the sRGB coding of the same light,
// then the profile's matrix in linear light (Rust works both out, psd_color.rs).
// WebKit (the Mac build) applies no Canvas 2D filter: there the same steps run
// as a WebGL shader (gpufilters.ts), on the CPU as the last resort.

import type { ColorSpace } from '../../../lib/types'
import { canvasFilterWorks } from './canvasfilter'
import { colorSpaceInto } from './gpufilters'

const SVG_NS = 'http://www.w3.org/2000/svg'
let host: SVGSVGElement | null = null
const made = new Map<string, string>()
let serial = 0

/** `ctx.filter` value that shows a picture of `space` in sRGB. */
export function viewFilter(space: ColorSpace): string {
  const key = space.name + space.matrix.join(',') + space.tables.map((t) => t.join('.')).join('|')
  const known = made.get(key)
  if (known) return known
  if (!host) {
    host = document.createElementNS(SVG_NS, 'svg')
    host.setAttribute('width', '0')
    host.setAttribute('height', '0')
    host.setAttribute('aria-hidden', 'true')
    host.style.position = 'absolute'
    host.style.pointerEvents = 'none'
    document.body.appendChild(host)
  }
  const id = `mory-space-${++serial}`
  const f = document.createElementNS(SVG_NS, 'filter')
  f.id = id
  for (const [k, v] of [['x', '0'], ['y', '0'], ['width', '100%'], ['height', '100%']]) f.setAttribute(k!, v!)
  // 1. The document's tone curve, re-coded as sRGB (no conversion around it).
  const tables = document.createElementNS(SVG_NS, 'feComponentTransfer')
  tables.setAttribute('color-interpolation-filters', 'sRGB')
  tables.setAttribute('result', 'coded')
  ;['feFuncR', 'feFuncG', 'feFuncB'].forEach((name, c) => {
    const fn = document.createElementNS(SVG_NS, name)
    fn.setAttribute('type', 'table')
    fn.setAttribute('tableValues', space.tables[c]!.map((v) => (v / 255).toFixed(5)).join(' '))
    tables.appendChild(fn)
  })
  f.appendChild(tables)
  // 2. The primaries, in linear light (the filter decodes and re-codes sRGB round it).
  const m = space.matrix
  const matrix = document.createElementNS(SVG_NS, 'feColorMatrix')
  matrix.setAttribute('color-interpolation-filters', 'linearRGB')
  matrix.setAttribute('in', 'coded')
  matrix.setAttribute('type', 'matrix')
  matrix.setAttribute('values', `${m[0]} ${m[1]} ${m[2]} 0 0 ${m[3]} ${m[4]} ${m[5]} 0 0 ${m[6]} ${m[7]} ${m[8]} 0 0 0 0 0 1 0`)
  f.appendChild(matrix)
  host.appendChild(f)
  const url = `url(#${id})`
  made.set(key, url)
  return url
}

/** The picture in sRGB: for files and the clipboard, which assume sRGB. */
export function toSrgb(picture: HTMLCanvasElement, space: ColorSpace | null): HTMLCanvasElement {
  if (!space) return picture
  const out = document.createElement('canvas')
  out.width = picture.width
  out.height = picture.height
  const g = out.getContext('2d')!
  if (canvasFilterWorks()) {
    g.filter = viewFilter(space)
    g.drawImage(picture, 0, 0)
  } else if (!colorSpaceInto(out, picture, space.tables, space.matrix)) {
    g.drawImage(picture, 0, 0)
    convertPixels(out, space)
  }
  return out
}

/**
 * The colour profile shown in sRGB on the CPU, the same steps as the filter:
 * for WebKit without WebGL2 or a picture too big for a texture. Slow, and
 * used only when saving.
 */
function convertPixels(c: HTMLCanvasElement, space: ColorSpace): void {
  const g = c.getContext('2d', { willReadFrequently: true })!
  const img = g.getImageData(0, 0, c.width, c.height)
  const d = img.data
  const decode = (v: number): number => (v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4))
  const encode = (v: number): number => (v <= 0.0031308 ? v * 12.92 : 1.055 * Math.pow(v, 1 / 2.4) - 0.055)
  // Each channel's table, decoded to linear light, per byte value.
  const lin = space.tables.map((t) => Float64Array.from({ length: 256 }, (_, i) => decode((t[i] ?? i) / 255)))
  const m = space.matrix
  const clamp = (v: number): number => Math.min(1, Math.max(0, v))
  for (let i = 0; i < d.length; i += 4) {
    if (d[i + 3] === 0) continue
    const r = lin[0]![d[i]!]!
    const gg = lin[1]![d[i + 1]!]!
    const b = lin[2]![d[i + 2]!]!
    d[i] = Math.round(encode(clamp(m[0]! * r + m[1]! * gg + m[2]! * b)) * 255)
    d[i + 1] = Math.round(encode(clamp(m[3]! * r + m[4]! * gg + m[5]! * b)) * 255)
    d[i + 2] = Math.round(encode(clamp(m[6]! * r + m[7]! * gg + m[8]! * b)) * 255)
  }
  g.putImageData(img, 0, 0)
}

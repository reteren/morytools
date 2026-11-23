// Image > Recolor: the layer's colours are sorted into groups (one material's
// ramp, dark to light, is one group) and each group gets a new colour or a
// gradient. Unlike a gradient map, two colours of equal brightness in different
// groups stay apart. A layer of few colours is mapped colour by colour, so a
// sprite's palette keeps its size; a layer of many colours is mapped through
// 15-bit buckets and keeps each pixel's small difference from its bucket.
import type { Mask } from './mask'
import type { Rgb } from './deletecolor'
import { gradientLut, type Gradient } from './gradient'
import { labOf, rgbOf } from './replacecolor'

export type RecolorTarget = { kind: 'color'; color: Rgb } | { kind: 'gradient'; gradient: Gradient }

export interface RecolorGroup {
  /** The group's most used colour as 0xRRGGBB: finds "the same" group after a regrouping. */
  id: number
  /** Up to RAMP_SIZE colours, dark to light. */
  ramp: Rgb[]
  /** 0..1 of the counted pixels. */
  share: number
  base: Rgb
}

export interface RecolorOptions {
  /** One per group; null leaves the group as it is. */
  targets: readonly (RecolorTarget | null)[]
  /** 0..1: how much of each colour's difference from the group's base survives. */
  shades: number
  /** One old colour to one new colour, all different (only on a layer of few colours). */
  keepPalette: boolean
  /** Fades every other group, to show where this one is. */
  focus?: number | null
}

/** Above this many colours a layer is a picture, not a palette. */
export const EXACT_COLORS = 1024
export const MAX_GROUPS = 12
const MAX_NODES = 240
const RAMP_SIZE = 10
const NONE = 0xffff
/** Hue steps closer than about 20 degrees belong to one material. */
const SAME_MATERIAL = 0.14
const FADED = 0.16

/** Direction of the hue with greys at the centre, so a ramp's shades land together. */
function feature(lab: Float32Array, p: number, out: Float32Array, o: number): void {
  const a = lab[p + 1]!
  const b = lab[p + 2]!
  const chroma = Math.hypot(a, b)
  const strength = Math.min(1, chroma / 0.025)
  out[o] = chroma > 0 ? (a / chroma) * strength : 0
  out[o + 1] = chroma > 0 ? (b / chroma) * strength : 0
  out[o + 2] = lab[p]! * 0.4
}

const dist2 = (f: Float32Array, i: number, g: Float32Array, j: number): number => {
  const x = f[i]! - g[j]!
  const y = f[i + 1]! - g[j + 1]!
  const z = f[i + 2]! - g[j + 2]!
  return x * x + y * y + z * z
}

export class Recolorer {
  /** Every counted pixel's entry, NONE outside. */
  private readonly index: Uint16Array
  private readonly rgb: Uint8Array
  private readonly lab: Float32Array
  private readonly weight: Float64Array
  /** The entry's node in the merge tree. */
  private readonly node: Uint16Array
  private readonly merges: { a: number; b: number; cost: number }[] = []
  private readonly nodes: number
  private readonly total: number
  private groupOf: Int16Array
  private members: number[][] = []
  private bases: Float32Array = new Float32Array(0)
  /** Fewer colours than EXACT_COLORS: each entry is one real colour. */
  readonly exact: boolean
  readonly suggested: number
  readonly maxGroups: number

  constructor(
    private readonly src: ImageData,
    private readonly ox: number,
    private readonly oy: number,
    private readonly selection: Mask | null = null,
  ) {
    const n = src.width * src.height
    this.index = new Uint16Array(n).fill(NONE)
    const counted = this.count(0xffffff) ?? this.count(0xf8f8f8)!
    this.exact = counted.mask === 0xffffff
    const keys = [...counted.map.keys()]
    const m = keys.length
    this.rgb = new Uint8Array(m * 3)
    this.lab = new Float32Array(m * 3)
    this.weight = new Float64Array(m)
    this.node = new Uint16Array(m)
    let total = 0
    keys.forEach((key, e) => {
      const lift = this.exact ? 0 : 4
      const r = Math.min(255, ((key >> 16) & 255) + lift)
      const g = Math.min(255, ((key >> 8) & 255) + lift)
      const b = Math.min(255, (key & 255) + lift)
      this.rgb.set([r, g, b], e * 3)
      labOf(r, g, b, this.lab, e * 3)
      const w = counted.map.get(key)!.count
      this.weight[e] = w
      total += w
    })
    this.total = total
    this.fillIndex(counted.mask, new Map(keys.map((key, e) => [key, e])))
    this.nodes = this.buildTree()
    this.groupOf = new Int16Array(m)
    this.maxGroups = Math.min(MAX_GROUPS, this.nodes)
    let natural = this.nodes
    for (const merge of this.merges) {
      if (merge.cost > SAME_MATERIAL) break
      natural--
    }
    this.suggested = Math.max(Math.min(2, this.nodes), Math.min(8, natural))
  }

  get colors(): number {
    return this.weight.length
  }

  private counts(p: number, x: number, y: number): boolean {
    if (this.src.data[p + 3] === 0) return false
    const sel = this.selection
    if (!sel) return true
    const dx = x + this.ox
    const dy = y + this.oy
    return dx >= 0 && dy >= 0 && dx < sel.width && dy < sel.height && sel.data[dy * sel.width + dx]! > 0
  }

  /** The colours under `mask`, or null when an exact count passes the limit. */
  private count(mask: number): { mask: number; map: Map<number, { count: number }> } | null {
    const { width: w, height: h, data: d } = this.src
    const map = new Map<number, { count: number }>()
    for (let y = 0, p = 0; y < h; y++) {
      for (let x = 0; x < w; x++, p += 4) {
        if (!this.counts(p, x, y)) continue
        const key = ((d[p]! << 16) | (d[p + 1]! << 8) | d[p + 2]!) & mask
        const hit = map.get(key)
        if (hit) hit.count++
        else {
          if (mask === 0xffffff && map.size >= EXACT_COLORS) return null
          map.set(key, { count: 1 })
        }
      }
    }
    return { mask, map }
  }

  private fillIndex(mask: number, entries: Map<number, number>): void {
    const { width: w, height: h, data: d } = this.src
    for (let y = 0, p = 0, i = 0; y < h; y++) {
      for (let x = 0; x < w; x++, p += 4, i++) {
        if (this.counts(p, x, y)) this.index[i] = entries.get(((d[p]! << 16) | (d[p + 1]! << 8) | d[p + 2]!) & mask)!
      }
    }
  }

  /** Merges the most used colours pairwise, nearest first; the rest join their nearest. */
  private buildTree(): number {
    const m = this.colors
    const order = Array.from({ length: m }, (_, e) => e).sort((a, b) => this.weight[b]! - this.weight[a]!)
    const count = Math.min(MAX_NODES, m)
    const f = new Float32Array(count * 3)
    const w = new Float64Array(count)
    for (let k = 0; k < count; k++) {
      const e = order[k]!
      feature(this.lab, e * 3, f, k * 3)
      w[k] = Math.sqrt(this.weight[e]!)
      this.node[e] = k
    }
    const probe = new Float32Array(3)
    for (let k = count; k < m; k++) {
      const e = order[k]!
      feature(this.lab, e * 3, probe, 0)
      let best = 0
      let bestD = Infinity
      for (let j = 0; j < count; j++) {
        const d = dist2(probe, 0, f, j * 3)
        if (d < bestD) {
          bestD = d
          best = j
        }
      }
      this.node[e] = best
    }
    const live = new Uint8Array(count).fill(1)
    for (let step = 1; step < count; step++) {
      let a = -1
      let b = -1
      let cost = Infinity
      for (let i = 0; i < count; i++) {
        if (!live[i]) continue
        for (let j = i + 1; j < count; j++) {
          if (!live[j]) continue
          const d = dist2(f, i * 3, f, j * 3)
          if (d < cost) {
            cost = d
            a = i
            b = j
          }
        }
      }
      const sum = w[a]! + w[b]!
      for (let c = 0; c < 3; c++) f[a * 3 + c] = (f[a * 3 + c]! * w[a]! + f[b * 3 + c]! * w[b]!) / sum
      w[a] = sum
      live[b] = 0
      this.merges.push({ a, b, cost })
    }
    return count
  }

  /** Cuts the tree into `wanted` groups, largest first. */
  groups(wanted: number): RecolorGroup[] {
    const m = this.colors
    if (m === 0) return []
    const k = Math.max(1, Math.min(this.maxGroups, Math.round(wanted)))
    const root = Array.from({ length: this.nodes }, (_, i) => i)
    const find = (i: number): number => {
      while (root[i] !== i) i = root[i] = root[root[i]!]!
      return i
    }
    for (let s = 0; s < this.nodes - k; s++) root[find(this.merges[s]!.b)] = find(this.merges[s]!.a)
    const byRoot = new Map<number, number[]>()
    for (let e = 0; e < m; e++) {
      const r = find(this.node[e]!)
      const list = byRoot.get(r)
      if (list) list.push(e)
      else byRoot.set(r, [e])
    }
    const weightOf = (list: number[]) => list.reduce((sum, e) => sum + this.weight[e]!, 0)
    this.members = [...byRoot.values()].sort((a, b) => weightOf(b) - weightOf(a))
    this.bases = new Float32Array(this.members.length * 3)
    return this.members.map((list, g) => {
      list.sort((a, b) => this.lab[a * 3]! - this.lab[b * 3]!)
      let top = list[0]!
      let sum = 0
      const mean = [0, 0, 0]
      for (const e of list) {
        const v = this.weight[e]!
        this.groupOf[e] = g
        if (v > this.weight[top]!) top = e
        sum += v
        for (let c = 0; c < 3; c++) mean[c]! += this.lab[e * 3 + c]! * v
      }
      for (let c = 0; c < 3; c++) this.bases[g * 3 + c] = mean[c]! / sum
      const tmp = new Uint8ClampedArray(3)
      rgbOf(this.bases[g * 3]!, this.bases[g * 3 + 1]!, this.bases[g * 3 + 2]!, tmp, 0)
      return {
        id: (this.rgb[top * 3]! << 16) | (this.rgb[top * 3 + 1]! << 8) | this.rgb[top * 3 + 2]!,
        ramp: this.rampOf(list, (e) => [this.rgb[e * 3]!, this.rgb[e * 3 + 1]!, this.rgb[e * 3 + 2]!]),
        share: this.total ? sum / this.total : 0,
        base: [tmp[0]!, tmp[1]!, tmp[2]!],
      }
    })
  }

  private rampOf(list: number[], color: (e: number) => Rgb): Rgb[] {
    const size = Math.min(RAMP_SIZE, list.length)
    return Array.from({ length: size }, (_, i) => color(list[size === 1 ? 0 : Math.round((i * (list.length - 1)) / (size - 1))]!))
  }

  /** The group at a layer pixel, or -1. */
  groupAt(x: number, y: number): number {
    const { width: w, height: h } = this.src
    if (x < 0 || y < 0 || x >= w || y >= h) return -1
    const e = this.index[y * w + x]!
    return e === NONE ? -1 : this.groupOf[e]!
  }

  /** The new colour of every entry (3 bytes each); changed entries are flagged. */
  private mapped(o: RecolorOptions): { colors: Uint8ClampedArray; changed: Uint8Array } {
    const m = this.colors
    const colors = new Uint8ClampedArray(this.rgb)
    const changed = new Uint8Array(m)
    const keep = Math.max(0, Math.min(1, o.shades))
    const distinct = o.keepPalette && this.exact
    const toLab = new Float32Array(3)
    this.members.forEach((list, g) => {
      const target = o.targets[g]
      if (!target) return
      if (target.kind === 'color') {
        labOf(target.color[0], target.color[1], target.color[2], toLab, 0)
        const [L, A, B] = [this.bases[g * 3]!, this.bases[g * 3 + 1]!, this.bases[g * 3 + 2]!]
        for (const e of list) {
          const p = e * 3
          rgbOf(toLab[0]! + (this.lab[p]! - L) * keep, toLab[1]! + (this.lab[p + 1]! - A) * keep, toLab[2]! + (this.lab[p + 2]! - B) * keep, colors, p)
          changed[e] = 1
        }
        return
      }
      const lut = gradientLut(target.gradient, 1024)
      const low = this.lab[list[0]! * 3]!
      const span = this.lab[list[list.length - 1]! * 3]! - low
      list.forEach((e, rank) => {
        // By place in the ramp for a palette, so neighbours never collapse into one.
        const t = list.length === 1 ? 0.5 : distinct ? rank / (list.length - 1) : span > 0 ? (this.lab[e * 3]! - low) / span : 0.5
        const q = Math.round(t * 1023) * 4
        colors[e * 3] = lut[q]!
        colors[e * 3 + 1] = lut[q + 1]!
        colors[e * 3 + 2] = lut[q + 2]!
        changed[e] = 1
      })
    })
    if (distinct) this.keepApart(colors, changed)
    return { colors, changed }
  }

  /** Two old colours that landed on one new colour: the later moves by the smallest step. */
  private keepApart(colors: Uint8ClampedArray, changed: Uint8Array): void {
    const m = this.colors
    const used = new Set<number>()
    const keyAt = (p: number) => (colors[p]! << 16) | (colors[p + 1]! << 8) | colors[p + 2]!
    for (let e = 0; e < m; e++) if (!changed[e]) used.add(keyAt(e * 3))
    for (let e = 0; e < m; e++) {
      if (!changed[e]) continue
      const p = e * 3
      let key = keyAt(p)
      search: for (let step = 1; used.has(key) && step < 32; step++) {
        for (const sign of [1, -1]) {
          for (let c = 0; c < 3; c++) {
            const v = colors[p + c]! + sign * step
            if (v < 0 || v > 255) continue
            const shift = 16 - c * 8
            const next = (key & ~(255 << shift)) | (v << shift)
            if (!used.has(next)) {
              colors[p + c] = v
              key = next
              break search
            }
          }
        }
      }
      used.add(key)
    }
  }

  /** The ramp a group would have under these options, for the dialog's swatch. */
  rampAfter(group: number, o: RecolorOptions): Rgb[] {
    const list = this.members[group]
    if (!list) return []
    const { colors } = this.mapped(o)
    return this.rampOf(list, (e) => [colors[e * 3]!, colors[e * 3 + 1]!, colors[e * 3 + 2]!])
  }

  /** The layer recoloured, as a new ImageData. */
  render(o: RecolorOptions): ImageData {
    const { width: w, height: h, data: d } = this.src
    const out = new ImageData(new Uint8ClampedArray(d), w, h)
    const od = out.data
    const { colors, changed } = this.mapped(o)
    const sel = this.selection
    const focus = o.focus ?? null
    for (let y = 0, p = 0, i = 0; y < h; y++) {
      for (let x = 0; x < w; x++, p += 4, i++) {
        const e = this.index[i]!
        if (e === NONE) {
          if (focus !== null) od[p + 3] = d[p + 3]! * FADED
          continue
        }
        if (focus !== null && this.groupOf[e] !== focus) od[p + 3] = d[p + 3]! * FADED
        if (!changed[e]) continue
        let k = 1
        if (sel) k = sel.data[(y + this.oy) * sel.width + x + this.ox]! / 255
        const q = e * 3
        for (let c = 0; c < 3; c++) {
          const next = d[p + c]! + colors[q + c]! - this.rgb[q + c]!
          // Exact entries have no bucket offset, so `next` is the mapped colour itself.
          const value = next < 0 ? 0 : next > 255 ? 255 : next
          od[p + c] = d[p + c]! + (value - d[p + c]!) * k
        }
      }
    }
    return out
  }
}

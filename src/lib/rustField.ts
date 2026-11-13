/**
 * Rust that grows from what is bolted onto a plate (2.5.6, author: "rust is
 * heavier near the buttons, gathers at their corners and at the corners of
 * the frame, and spreads thinner over the rest").
 *
 * The baked textures (tools/gen_textures.py) cannot know where a tool puts
 * its buttons, and the Editor's option bar changes with every tool, so this
 * paints the rust at run time from the real layout, with the same recipe as
 * `home_field()`: corrosion is a smooth maximum of halos round every control
 * (heavier at their corners), crust along the plate's edges (heavier in its
 * corners) and the sheet's own sparse stains; runs drip down from the
 * thicker rust. Colour comes from the author's runs (`surface()` in
 * gen_textures.py, ported below), 1 texel = 2 px, grain per texel, and the
 * border between iron and rust is ragged (random threshold per texel).
 *
 * Only rust is drawn: where the corrosion is low the canvas is transparent
 * and the plate's own steel shows, so the brushed iron stays the baked one.
 *
 * Use: `<header class="plate" use:rustField={{ seed, targets: '.btn' }}>`.
 * The host gets `isolation: isolate`; the canvas sits under its content.
 */

import { isSimple, onDesignChange } from './design.svelte'

export interface RustOptions {
  /** Same seed, same stains: a plate keeps its look between visits. */
  seed: number
  /** Controls the rust gathers round (selector, searched inside the host). */
  targets?: string
  /** Crust along the host's edges, 0..1: top, right, bottom, left. */
  edges?: [number, number, number, number]
  /** How far a control's halo reaches, texels. */
  reach?: number
  /** How strong a control's halo is, 0..1. */
  halo?: number
  /** How far the edge crust reaches, texels. */
  edgeReach?: number
  /** How far the corner blooms reach, texels (default 1.9 × edgeReach): a
   *  long low recess wants thin crust along its walls and rust that creeps
   *  far in from its corners (2.8.9, the home tab bay). */
  cornerReach?: number
  /** Stains on the open sheet, 0..1. */
  stains?: number
  /** Corrosion everywhere, 0..1: no clean steel left on the sheet, the
   *  stains and halos only thicken it (2.6.8, the gradient window). */
  floor?: number
  /** Runs per texel of rust edge (0 = none). */
  drips?: number
  /** Texels over which rust fades into the iron: the field is blurred by
   *  this much before the runs are drawn, so stains and halos melt into the
   *  steel instead of ending at an edge (0 = as before; 2.7.5, the gradient
   *  window). */
  smooth?: number
  /** Scales how far the runs reach (1 = as the plates; a tall narrow girder
   *  wants longer ones, 2.7.3). */
  dripLength?: number
  /** 0..1: rust that spreads wide and fades smoothly instead of gathering
   *  in tight blooms; how thick it gets wanders from place to place, and the
   *  grain is gentler (2.6.2, the Editor's tool column). */
  soft?: number
  /** Paint as the baked plate frames (`plate_frame()` in gen_textures.py)
   *  instead of opaque islands: the rust is a see-through stain fading into
   *  the iron, lit by its own flecks, drawn at 1 px and averaged 2x2, so it
   *  has many more shades (2.6.6, author: the Editor's header and tool column
   *  "too strange, few colours; like the panel on the right"). */
  blend?: boolean
  /** Text that must stay readable: rust under it stays light (selector). */
  clean?: string
  /** Containers whose contents are not part of the plate (open menus). */
  ignore?: string
}

const TEXEL = 2
const K = 14 // smooth maximum sharpness, as home_field

// ---- noise ---------------------------------------------------------------

function hash(x: number, y: number, seed: number): number {
  let h = (x * 374761393 + y * 668265263 + seed * 2147483647) | 0
  h = Math.imul(h ^ (h >>> 13), 1274126177)
  h ^= h >>> 16
  return (h >>> 0) / 4294967295
}

/** Value noise in -1..1 over host texels, cell size cx × cy. */
function noise(x: number, y: number, cx: number, cy: number, seed: number): number {
  const sx = x / cx
  const sy = y / cy
  const ix = Math.floor(sx)
  const iy = Math.floor(sy)
  let fx = sx - ix
  let fy = sy - iy
  fx = fx * fx * (3 - 2 * fx)
  fy = fy * fy * (3 - 2 * fy)
  const a = hash(ix, iy, seed)
  const b = hash(ix + 1, iy, seed)
  const c = hash(ix, iy + 1, seed)
  const d = hash(ix + 1, iy + 1, seed)
  return ((a * (1 - fx) + b * fx) * (1 - fy) + (c * (1 - fx) + d * fx) * fy) * 2 - 1
}

/** Texel-scale mottle, about -1..1 (gen_textures.py grain()). */
function grain(x: number, y: number, seed: number): number {
  return 0.55 * noise(x, y, 3, 3, seed) + 0.25 * noise(x, y, 1.5, 1.5, seed + 1) + 0.9 * (hash(x, y, seed + 2) - 0.5)
}

function smoothstep(t: number): number {
  const v = t < 0 ? 0 : t > 1 ? 1 : t
  return v * v * (3 - 2 * v)
}

// ---- colour: the author's runs (gen_textures.py, 2026-11-03) -------------

type Run = number[][]

function run(hexes: string[]): Run {
  const rgb = hexes.map((h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16)))
  const luma = (c: number[]) => 0.2126 * c[0]! + 0.7152 * c[1]! + 0.0722 * c[2]!
  return rgb.sort((a, b) => luma(a) - luma(b))
}

const IRON_COLD = run(['#5f595d', '#666867', '#6d6f6a', '#86888a', '#989da0', '#a6a6a4', '#bfbdc0', '#c4c4c4', '#d1d0cf'])
const IRON_WARM = run(['#605d56', '#64615c', '#696562', '#6b6b6a', '#7d7772', '#8f8f8d', '#b7b7b7', '#c7c5c4', '#d1d0cf'])
const ROT_COLD = run(['#5f4e44', '#716664', '#72655d', '#756b6a', '#897b72', '#92756d', '#95897d'])
const ROT_WARM = run(['#584c40', '#767062', '#857a68', '#8b7f6f', '#8c8074', '#95897d'])
const MID_COLD = run(['#563c2f', '#644435', '#795d52', '#7c5f51'])
const MID_WARM = run(['#503721', '#563927', '#655234', '#71604e', '#785d4c'])
const DARK = run(['#290200', '#2b0e0a', '#321915', '#34110b', '#461c10', '#4c2111', '#51271b'])
const ROT_AT = 0.4
const RUST_AT = 0.72
const CRUST_SOFTEN = 0.6

function along(colors: Run, t: number, out: number[]): number[] {
  const v = Math.min(1, Math.max(0, t)) * (colors.length - 1)
  const i = Math.min(colors.length - 2, Math.floor(v))
  const f = v - i
  for (let k = 0; k < 3; k++) out[k] = colors[i]![k]! * (1 - f) + colors[i + 1]![k]! * f
  return out
}

const ta = [0, 0, 0]
const tb = [0, 0, 0]

function warmCold(cold: Run, warm: Run, light: number, temperature: number, out: number[]): number[] {
  const w = (Math.min(1, Math.max(-1, temperature)) + 1) / 2
  along(cold, light, ta)
  along(warm, light, tb)
  for (let k = 0; k < 3; k++) out[k] = ta[k]! * (1 - w) + tb[k]! * w
  return out
}

const iron = [0, 0, 0]
const rot = [0, 0, 0]
const mid = [0, 0, 0]
const dark = [0, 0, 0]
const soft = [0, 0, 0]

/** Colour of a texel: corrosion c (0 iron .. 1 crust), lightness, temperature. */
function surface(c: number, light: number, temperature: number, out: number[]): number[] {
  warmCold(IRON_COLD, IRON_WARM, light, temperature + 0.6 * smoothstep(c / ROT_AT), iron)
  const rl = 0.5 + (light - 0.5) * 0.65
  warmCold(ROT_COLD, ROT_WARM, rl, temperature, rot)
  warmCold(MID_COLD, MID_WARM, rl, temperature, mid)
  along(DARK, rl, dark)
  warmCold(MID_COLD, MID_WARM, rl * 0.5, temperature, soft)
  const a = smoothstep(c / ROT_AT)
  const b = smoothstep((c - ROT_AT) / (RUST_AT - ROT_AT))
  const d = smoothstep((c - RUST_AT) / (1 - RUST_AT))
  for (let k = 0; k < 3; k++) {
    const crust = dark[k]! * (1 - CRUST_SOFTEN) + soft[k]! * CRUST_SOFTEN
    let v = iron[k]! * (1 - a) + rot[k]! * a
    v = v * (1 - b) + mid[k]! * b
    out[k] = v * (1 - d) + crust * d
  }
  return out
}

// ---- the field -----------------------------------------------------------

export interface Box {
  x0: number
  y0: number
  x1: number
  y1: number
}

export interface Layout {
  width: number // texels
  height: number
  targets: Box[] // texels, host coordinates
  clean: Box[]
}

/** Three box passes each way (about a Gaussian), edges clamped, in place. */
function blurField(c: Float32Array, w: number, h: number, r: number): void {
  if (r < 1) return
  const tmp = new Float32Array(Math.max(w, h))
  const run = (len: number, at: (i: number) => number) => {
    for (let pass = 0; pass < 3; pass++) {
      let sum = 0
      for (let i = -r; i <= r; i++) sum += c[at(Math.min(len - 1, Math.max(0, i)))]!
      for (let i = 0; i < len; i++) {
        tmp[i] = sum / (2 * r + 1)
        sum += c[at(Math.min(len - 1, i + r + 1))]! - c[at(Math.max(0, i - r))]!
      }
      for (let i = 0; i < len; i++) c[at(i)] = tmp[i]!
    }
  }
  for (let y = 0; y < h; y++) run(w, (i) => y * w + i)
  for (let x = 0; x < w; x++) run(h, (i) => i * w + x)
}

/** Corrosion 0..1 per texel for one layout. */
export function corrosion(layout: Layout, o: RustOptions): Float32Array {
  const { width: w, height: h } = layout
  const seed = o.seed
  const edges = o.edges ?? [0, 0, 0, 0]
  const reach = o.reach ?? 9
  const haloAmount = o.halo ?? 0.92
  const soft = o.soft ?? 0
  const edgeReach = o.edgeReach ?? 10
  const stains = o.stains ?? 0.5
  const floor = o.floor ?? 0
  const acc = new Float32Array(w * h)

  // The open sheet: sparse stains, a few of them thick (author: "stains and
  // drips so the iron does not look monotonous").
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      // Round stains of a few sizes, most of the sheet clean between them.
      const cover = 0.55 * noise(x, y, 19, 17, seed + 1) + 0.32 * noise(x, y, 9, 8, seed + 2) + 0.18 * noise(x, y, 3.5, 3.5, seed + 3)
      const zones = noise(x, y, 120, 120, seed + 21)
      const s = Math.max(0, (cover + 0.15 * zones - 0.44 + 0.2 * stains) / 0.45) * (0.35 + 0.7 * stains)
      // The floor wanders a little, rot thinner and thicker by turns.
      const base = floor > 0 ? floor * (0.85 + 0.3 * noise(x, y, 40, 34, seed + 22)) : 0
      acc[y * w + x] = Math.exp(K * Math.min(1, Math.max(s, base)))
    }
  }

  const add = (x: number, y: number, part: number) => {
    if (part > 0) acc[y * w + x]! += Math.exp(K * Math.min(1, part)) - 1
  }

  // The frame: crust along each edge, heavier in the corners.
  if (edges.some((e) => e > 0)) {
    const corner = o.cornerReach ?? edgeReach * 1.9
    for (let y = 0; y < h; y++) {
      for (let x = 0; x < w; x++) {
        const wander = 1 + 0.45 * noise(x, y, 14, 14, seed + 9) + 0.2 * noise(x, y, 4, 4, seed + 10)
        const ds = [y, w - 1 - x, h - 1 - y, x]
        let part = 0
        for (let i = 0; i < 4; i++) {
          if (!edges[i]) continue
          const t = 1 - (ds[i]! * wander) / edgeReach
          if (t > 0) part = Math.max(part, edges[i]! * t ** 1.5)
        }
        // Corners: where two crusts meet, a round bloom twice as deep.
        for (const [cx, cy, a, b] of [
          [0, 0, 3, 0],
          [w - 1, 0, 0, 1],
          [w - 1, h - 1, 1, 2],
          [0, h - 1, 2, 3],
        ] as const) {
          const e = Math.min(edges[a]!, edges[b]!) || Math.max(edges[a]!, edges[b]!) * 0.5
          if (!e) continue
          const t = 1 - (Math.hypot(x - cx, y - cy) * wander) / corner
          if (t > 0) part = Math.max(part, e * Math.min(1, 1.3 * t ** 0.9))
        }
        add(x, y, part)
      }
    }
  }

  // Halos round the controls, a bloom at each of their corners.
  for (const r of layout.targets) {
    const pad = Math.ceil(reach * 1.8)
    const sx0 = Math.max(0, Math.floor(r.x0) - pad)
    const sy0 = Math.max(0, Math.floor(r.y0) - pad)
    const sx1 = Math.min(w, Math.ceil(r.x1) + pad)
    const sy1 = Math.min(h, Math.ceil(r.y1) + pad)
    for (let y = sy0; y < sy1; y++) {
      for (let x = sx0; x < sx1; x++) {
        const dx = Math.max(r.x0 - x, x - r.x1, 0)
        const dy = Math.max(r.y0 - y, y - r.y1, 0)
        // Under the control too: a control with see-through parts (a slider
        // is a thin track in a taller box) must not leave a clean hole in
        // the rust round it (2.6.4, author).
        const wander = 1 + 0.35 * noise(x, y, 9, 9, seed + 11) + 0.15 * noise(x, y, 3, 3, seed + 12)
        const d = Math.hypot(dx, dy) * wander
        // Soft: whole stretches thinner or thicker, smoothly.
        const vary = 1 - 0.4 * soft * (0.5 + 0.5 * noise(x, y, 22, 26, seed + 40))
        const clump = (0.8 + 0.3 * noise(x, y, 7, 7, seed + 13) * (1 - 0.6 * soft)) * vary
        // Along a side: a thin seam of rot; out of each corner: a bloom.
        let part = Math.max(0, 1 - d / reach) ** (1.4 - 0.5 * soft) * clump * haloAmount * 1.05
        const cx = x < (r.x0 + r.x1) / 2 ? r.x0 : r.x1
        const cy = y < (r.y0 + r.y1) / 2 ? r.y0 : r.y1
        const dc = Math.hypot(x - cx, y - cy) * wander
        part = Math.max(part, haloAmount * (1.25 - 0.3 * soft) * clump * Math.max(0, 1 - dc / (reach * 1.3)) ** 1.1)
        add(x, y, part)
      }
    }
  }

  const c = new Float32Array(w * h)
  for (let i = 0; i < c.length; i++) c[i] = Math.log(acc[i]!) / K
  if (o.smooth && o.smooth > 0) blurField(c, w, h, Math.round(o.smooth))

  // Runs: down from the bottom edge of thick rust (controls, the top crust,
  // the stains), each its own length, wandering a texel now and then.
  const density = o.drips ?? 0.09
  if (density > 0) {
    for (let x = 0; x < w; x++) {
      let below = 0
      for (let y = 1; y < h; y++) {
        const here = c[y * w + x]!
        const up = c[(y - 1) * w + x]!
        // An edge where thick rust ends above thinner iron.
        if (up > 0.62 && here < up - 0.08 && below <= 0) {
          const r = hash(x, y, seed + 31)
          if (r < density) {
            const length = Math.round(
              (4 + Math.floor(hash(x, y, seed + 32) * (hash(x, y, seed + 33) < 0.2 ? 22 : 10))) * (o.dripLength ?? 1),
            )
            let xx = x
            for (let s = 0; s < length && y + s < h; s++) {
              if (hash(xx, y + s, seed + 34) < 0.16) xx = Math.min(w - 1, Math.max(0, xx + (hash(xx, y + s, seed + 35) < 0.5 ? -1 : 1)))
              const v = 0.36 + (up - 0.36) * (1 - s / length) ** 0.8
              const i = (y + s) * w + xx
              if (c[i]! < v) c[i] = v
              // wide at the source, a texel wide further down
              if (s < 2 && xx + 1 < w && c[i + 1]! < v - 0.08) c[i + 1] = v - 0.08
            }
            below = 3
          }
        }
        below--
      }
    }
  }

  // Readable text: whatever lies under a label stays light rot at most,
  // eased in over a few texels round it; a hard cut drew a pale box round
  // the label (2.6.4, author: "a semi-transparent square near some items").
  const feather = 5
  for (const r of layout.clean) {
    for (let y = Math.max(0, Math.floor(r.y0) - feather); y < Math.min(h, Math.ceil(r.y1) + feather + 1); y++) {
      for (let x = Math.max(0, Math.floor(r.x0) - feather); x < Math.min(w, Math.ceil(r.x1) + feather + 1); x++) {
        const i = y * w + x
        if (c[i]! <= 0.3) continue
        const d = Math.hypot(Math.max(r.x0 - x, x - r.x1, 0), Math.max(r.y0 - y, y - r.y1, 0))
        const k = smoothstep(1 - d / feather)
        c[i] = c[i]! * (1 - k) + (0.3 + (c[i]! - 0.3) * 0.15) * k
      }
    }
  }
  return c
}

/** Paints a field into RGBA texels: rust where corroded, clear elsewhere. */
export function paint(c: Float32Array, w: number, h: number, seed: number, threshold = 0.24, grainAmount = 1): ImageData {
  const img = new ImageData(w, h)
  const px = img.data
  const color = [0, 0, 0]
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const i = y * w + x
      const g = grain(x, y, seed + 5) * grainAmount
      const c0 = c[i]!
      // As home_field: grain in the corrosion itself, a clumpy mottle where
      // the rust is thicker (2.5.7, author: "4x the shades, as rusty as the
      // home screen").
      const v = Math.min(1, Math.max(0, c0 + 0.1 * noise(x, y, 6, 6, seed + 12) * smoothstep(c0 / 0.3) + 0.12 * g))
      // The ragged border: every texel has its own threshold, so rust eats
      // the iron in islands of 1-3 texels before it closes up.
      if (v < threshold + 0.1 * (hash(x, y, seed + 6) - 0.3) + 0.04 * noise(x, y, 3, 3, seed + 7)) continue
      // The iron's own light under the rust (iron_light()): long sheen bands,
      // brush streaks along the rows, texel noise; the rust keeps it, so its
      // browns run from near-black crust to pale greying rot.
      const iron =
        0.46 +
        0.17 * noise(x, y, 70, 9, seed + 14) +
        0.08 * noise(x, y, 70, 2.5, seed + 17) +
        0.05 * noise(x, y, 16, 16, seed + 18) +
        0.05 * noise(x, y, 24, 1, seed + 19) +
        0.1 * (hash(x, y, seed + 20) - 0.5)
      const mottle = 0.12 * g * Math.min(1, v * 2)
      const light = Math.min(1, Math.max(0, 0.2 + 0.7 * iron + mottle))
      // Cold and warm stretches at the scale of a panel, not of a window:
      // a header is only a few dozen texels tall.
      const temp = Math.max(-1, Math.min(1, 0.8 * noise(x, y, 48, 30, seed + 15) + 0.45 * noise(x, y, 14, 12, seed + 16) + 0.2 * noise(x, y, 5, 5, seed + 21)))
      surface(v, light, temp, color)
      px[i * 4] = color[0]!
      px[i * 4 + 1] = color[1]!
      px[i * 4 + 2] = color[2]!
      px[i * 4 + 3] = 255
    }
  }
  return img
}

/** Corrosion between texel centres (bilinear), for the 1 px pass. */
function sample(c: Float32Array, w: number, h: number, x: number, y: number): number {
  const fx0 = Math.min(w - 1, Math.max(0, x))
  const fy0 = Math.min(h - 1, Math.max(0, y))
  const ix = Math.min(w - 2, Math.floor(fx0))
  const iy = Math.min(h - 2, Math.floor(fy0))
  if (ix < 0 || iy < 0) return c[Math.round(fy0) * w + Math.round(fx0)]!
  const fx = fx0 - ix
  const fy = fy0 - iy
  const a = c[iy * w + ix]!
  const b = c[iy * w + ix + 1]!
  const d = c[(iy + 1) * w + ix]!
  const e = c[(iy + 1) * w + ix + 1]!
  return (a * (1 - fx) + b * fx) * (1 - fy) + (d * (1 - fx) + e * fx) * fy
}

/** The plate frames' recipe (`plate_frame()`): every texel is four 1 px
 *  samples, each with its own fleck, grain, light and see-through alpha;
 *  colour and alpha are averaged 2x2 as `halved()` does. Where the rust is
 *  thin the steel shows through it, so iron, rot, rust and crust blend into
 *  each other instead of meeting at a ragged cut. */
export function paintBlended(c: Float32Array, w: number, h: number, seed: number): ImageData {
  const img = new ImageData(w, h)
  const px = img.data
  const color = [0, 0, 0]
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const near = c[y * w + x]!
      // Skip clean iron fast: nothing within reach of a visible stain.
      if (near < 0.02 && (x === 0 || c[y * w + x - 1]! < 0.02) && (x === w - 1 || c[y * w + x + 1]! < 0.02)) continue
      let r = 0
      let g = 0
      let b = 0
      let a = 0
      for (let j = 0; j < 2; j++) {
        for (let i = 0; i < 2; i++) {
          // 1 px coordinates, as the frames are drawn before halving.
          const X = x * 2 + i
          const Y = y * 2 + j
          const base = sample(c, w, h, x - 0.25 + i * 0.5, y - 0.25 + j * 0.5)
          const fleck = 0.7 * noise(X, Y, 8, 8, seed + 40) + 0.3 * noise(X, Y, 3, 3, seed + 41)
          const gr = 0.55 * noise(X, Y, 3, 3, seed + 42) + 0.25 * noise(X, Y, 1.5, 1.5, seed + 43) + 0.9 * (hash(X, Y, seed + 44) - 0.5)
          // Patches: thick rust breaks into crust here, thins to rot and
          // bare iron there, so a field of merged halos still shows the
          // whole ladder (crust, rust, rot, iron) instead of one brown.
          const patch = 0.6 * noise(X, Y, 34, 30, seed + 53) + 0.4 * noise(X, Y, 13, 13, seed + 54)
          const body = smoothstep(base / 0.25)
          const v = Math.min(1, Math.max(0, base ** 1.1 + 0.26 * patch * body + 0.2 * fleck * body + 0.14 * gr * smoothstep(base / 0.15)))
          // See-through where thin; a touch of per-pixel raggedness at the rim.
          const alpha = smoothstep((v - 0.05 + 0.06 * (hash(X, Y, seed + 45) - 0.5)) / 0.32)
          if (alpha <= 0) continue
          const gl = 0.55 * noise(X, Y, 3, 3, seed + 46) + 0.25 * noise(X, Y, 1.5, 1.5, seed + 47) + 0.9 * (hash(X, Y, seed + 48) - 0.5)
          const light = Math.min(1, Math.max(0, 0.5 + 0.25 * fleck + 0.14 * gl + 0.08 * noise(X, Y, 140, 18, seed + 49)))
          const temp = Math.max(-1, Math.min(1, 0.95 * noise(X, Y, 160, 160, seed + 50) + 0.35 * noise(X, Y, 40, 40, seed + 51) + 0.3 * noise(X, Y, 11, 11, seed + 52)))
          surface(v, light, temp, color)
          r += color[0]! * alpha
          g += color[1]! * alpha
          b += color[2]! * alpha
          a += alpha
        }
      }
      if (a <= 0) continue
      const k = y * w + x
      px[k * 4] = r / a
      px[k * 4 + 1] = g / a
      px[k * 4 + 2] = b / a
      px[k * 4 + 3] = Math.round((a / 4) * 255)
    }
  }
  return img
}

// ---- the Svelte action ---------------------------------------------------

function boxOf(el: Element, host: DOMRect): Box | null {
  const b = el.getBoundingClientRect()
  if (b.width < 2 || b.height < 2) return null
  return {
    x0: (b.left - host.left) / TEXEL,
    y0: (b.top - host.top) / TEXEL,
    x1: (b.right - host.left) / TEXEL - 1,
    y1: (b.bottom - host.top) / TEXEL - 1,
  }
}

export function rustField(host: HTMLElement, initial: RustOptions) {
  let options = initial
  const box = document.createElement('div')
  box.className = 'rust-field'
  box.setAttribute('aria-hidden', 'true')
  Object.assign(box.style, { position: 'absolute', inset: '0', overflow: 'hidden', zIndex: '-1', pointerEvents: 'none' })
  const canvas = document.createElement('canvas')
  Object.assign(canvas.style, { position: 'absolute', left: '0', top: '0', imageRendering: 'pixelated' })
  box.appendChild(canvas)
  host.prepend(box)
  if (getComputedStyle(host).position === 'static') host.style.position = 'relative'
  host.style.isolation = 'isolate'

  let last = ''
  let frame = 0
  const draw = () => {
    frame = 0
    // The Simple design has no rust (D-072): free the canvas, paint again
    // if the design comes back to Foundry.
    if (isSimple()) {
      canvas.width = 0
      canvas.height = 0
      last = ''
      return
    }
    const hb = host.getBoundingClientRect()
    if (hb.width < 4 || hb.height < 4) return
    const w = Math.ceil(hb.width / TEXEL)
    const h = Math.ceil(hb.height / TEXEL)
    const ignore = options.ignore ?? '.menu, [role="menu"], [role="listbox"], .rust-field'
    const inside = (el: Element) => {
      const skip = el.closest(ignore)
      return !skip || skip === host || !host.contains(skip)
    }
    const list = (sel?: string) =>
      sel ? [...host.querySelectorAll(sel)].filter(inside).map((el) => boxOf(el, hb)).filter((b): b is Box => !!b) : []
    const layout: Layout = { width: w, height: h, targets: list(options.targets), clean: list(options.clean) }
    const key = JSON.stringify([layout, options])
    if (key === last) return
    last = key
    canvas.width = w
    canvas.height = h
    canvas.style.width = `${w * TEXEL}px`
    canvas.style.height = `${h * TEXEL}px`
    const c = corrosion(layout, options)
    const image = options.blend ? paintBlended(c, w, h, options.seed) : paint(c, w, h, options.seed, 0.24, 1 - 0.55 * (options.soft ?? 0))
    canvas.getContext('2d')!.putImageData(image, 0, 0)
  }
  const schedule = () => {
    if (!frame) frame = requestAnimationFrame(draw)
  }
  const resize = new ResizeObserver(schedule)
  resize.observe(host)
  const mutations = new MutationObserver((records) => {
    if (records.some((r) => !box.contains(r.target))) schedule()
  })
  mutations.observe(host, { childList: true, subtree: true })
  // Fonts settle the width of text buttons after the first frame.
  void document.fonts?.ready.then(schedule)
  const offDesign = onDesignChange(schedule)
  schedule()

  return {
    update(next: RustOptions) {
      options = next
      schedule()
    },
    destroy() {
      cancelAnimationFrame(frame)
      resize.disconnect()
      mutations.disconnect()
      offDesign()
      box.remove()
    },
  }
}

/** `rustField` that can be switched off: null paints nothing (one dialog
 *  element shows several dialogs, and only some of them rust over). */
export function rustFieldIf(host: HTMLElement, initial: RustOptions | null) {
  let inner: ReturnType<typeof rustField> | null = initial ? rustField(host, initial) : null
  return {
    update(next: RustOptions | null) {
      if (next && inner) inner.update(next)
      else if (next) inner = rustField(host, next)
      else if (inner) {
        inner.destroy()
        inner = null
      }
    },
    destroy() {
      inner?.destroy()
    },
  }
}

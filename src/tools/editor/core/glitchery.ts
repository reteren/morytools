// Filter > Glitchery: a picture as a damaged file. This file holds what needs
// no GPU: the knobs, the presets, the quantization tables and the walk through
// the damaged stream. The pixels are done in glitchgpu.ts.
//
// The look comes from doing what a decoder does, not from drawing blocks over
// the picture: real DCT blocks, real quantization tables (the encoder's and a
// broken one for the decoder), and errors that carry on from block to block
// until the stream finds its place again.

import { effectiveValues, type Knob, type KnobSection, type KnobValues } from './paneleffect'

export const GLITCH_BLOCKS = [4, 8, 16, 32, 64] as const
export const GLITCH_MOSH_BLOCKS = [8, 16, 32, 64, 128] as const
export const GLITCH_BLENDS = ['normal', 'lighten', 'darken', 'screen', 'multiply', 'overlay', 'hard-light', 'difference', 'exclusion', 'color', 'luminosity'] as const
export const LOST_FILLS = ['gray', 'black', 'green', 'repeat', 'static'] as const

const num = (key: string, min: number, max: number, value = 0, parent?: string, step = 1): Knob => ({ key, min, max, step, value, parent })
const pick = (key: string, options: readonly string[], value = 0, parent?: string): Knob => ({ key, min: 0, max: options.length - 1, step: 1, value, parent, options })
/** Changes how the others work, nothing alone; always shown. */
const how = (k: Knob): Knob => ({ ...k, passive: true })

const HUE_TRACK = 'linear-gradient(to right, #0ff, #00f, #f0f, #f00, #ff0, #0f0, #0ff)'

export const GLITCH_SECTIONS: KnobSection[] = [
  {
    id: 'resolution',
    knobs: [
      // The longest side in pixels; 0 is the picture's own size.
      num('resolution', 0, 16384),
      pick('resDown', ['average', 'nearest'], 0, 'resolution'),
      pick('resUp', ['pixels', 'smooth'], 0, 'resolution'),
      pick('resReal', ['keep', 'shrink'], 0, 'resolution'),
    ],
  },
  {
    id: 'compression',
    knobs: [
      num('compression', 0, 100),
      how(pick('blockSize', GLITCH_BLOCKS.map(String), 1)),
      num('acGain', 0, 4, 1, undefined, 0.01),
      pick('chroma', ['full', 'half', 'quarter', 'eighth']),
      pick('chromaEdges', ['blocks', 'smooth'], 0, 'chroma'),
      num('starve', 0, 100),
      how(pick('overflow', ['clamp', 'wrap', 'mirror'])),
    ],
  },
  {
    id: 'quant',
    knobs: [
      num('breaking', 0, 64),
      num('maxRandom', 1, 255, 255, 'breaking'),
      how(num('chromaLuma', -1, 1, 0, undefined, 0.01)),
      num('mismatch', 0, 100),
      num('qtcPos', -1, 63, -1),
      num('qtcValue', 1, 255, 16, 'qtcPos'),
      pick('qtcTarget', ['both', 'luma', 'chroma'], 0, 'qtcPos'),
    ],
  },
  {
    id: 'corruption',
    knobs: [
      num('corruption', 0, 100),
      num('dmgLength', 0, 100, 35, 'corruption'),
      num('dmgStart', 0, 100, 0, 'corruption', 0.5),
      num('dmgEnd', 0, 100, 100, 'corruption', 0.5),
      num('detailLoss', 0, 100, 50, 'corruption'),
      num('drift', 0, 100, 35, 'corruption'),
      num('colorDrift', 0, 100, 45, 'corruption'),
      num('slip', 0, 100, 30, 'corruption'),
      num('scramble', 0, 100, 25, 'corruption'),
      num('lost', 0, 100, 10, 'corruption'),
      pick('lostFill', LOST_FILLS, 0, 'corruption'),
      pick('scan', ['rows', 'columns'], 0, 'corruption'),
    ],
  },
  {
    id: 'mosh',
    knobs: [
      num('mosh', 0, 100),
      num('moshDist', 0, 800, 120, 'mosh'),
      num('moshAngle', -180, 180, 0, 'mosh'),
      num('moshTurn', 0, 100, 35, 'mosh'),
      num('moshFrames', 1, 24, 8, 'mosh'),
      pick('moshBlock', GLITCH_MOSH_BLOCKS.map(String), 1, 'mosh'),
      num('moshClump', 0, 100, 45, 'mosh'),
      num('moshResidual', 0, 100, 25, 'mosh'),
    ],
  },
  {
    id: 'tear',
    knobs: [
      num('tear', 0, 100),
      num('tearSize', 1, 400, 40, 'tear'),
      num('tearShift', 0, 100, 15, 'tear'),
      pick('tearDir', ['rows', 'columns'], 0, 'tear'),
      pick('tearEdge', ['wrap', 'stretch', 'empty'], 0, 'tear'),
      num('swap', 0, 100),
      num('swapSize', 4, 400, 48, 'swap'),
      num('stutter', 0, 100),
      num('stutterSize', 2, 300, 24, 'stutter'),
    ],
  },
  {
    id: 'sort',
    knobs: [
      num('sort', 0, 100),
      num('sortLength', 8, 2000, 260, 'sort'),
      num('sortLow', 0, 100, 25, 'sort'),
      num('sortHigh', 0, 100, 85, 'sort'),
      pick('sortDir', ['right', 'left', 'down', 'up'], 0, 'sort'),
    ],
  },
  {
    id: 'color',
    knobs: [
      num('split', 0, 200),
      num('splitAngle', -180, 180, 0, 'split'),
      num('chromaX', -300, 300),
      num('chromaY', -300, 300),
      num('bleed', 0, 300),
      num('fry', 0, 100),
      num('saturation', -100, 200),
      { ...num('hue', -180, 180), track: HUE_TRACK },
      pick('channels', ['rgb', 'rbg', 'grb', 'gbr', 'brg', 'bgr']),
    ],
  },
  {
    id: 'bytes',
    knobs: [
      num('byteSlip', 0, 100),
      num('bits', 1, 8, 8),
      num('bitShift', 0, 7),
      num('xor', 0, 255),
      num('skew', -100, 100),
      num('interlace', -200, 200),
      how(num('bytesArea', 0, 100, 100)),
      how(num('bytesBand', 1, 400, 40)),
    ],
  },
  {
    id: 'signal',
    knobs: [
      num('noise', 0, 100),
      num('noiseSize', 1, 32, 1, 'noise'),
      num('dropouts', 0, 100),
      num('scanlines', 0, 100),
      num('scanSize', 2, 40, 4, 'scanlines'),
      num('wobble', 0, 200),
      num('wobbleSize', 1, 100, 30, 'wobble'),
      num('ghost', 0, 100),
      num('ghostDist', -300, 300, 40, 'ghost'),
      num('roll', 0, 100),
    ],
  },
  // New sections go last: a layer keeps its switched-off ones as bits in this order.
  {
    id: 'output',
    knobs: [
      how({ ...pick('blend', GLITCH_BLENDS), optionNames: 'editor.blendMode' }),
      how(num('opacity', 0, 100, 100)),
      how(num('area', 0, 100, 100)),
      how(num('areaSize', 4, 600, 80)),
      how(pick('tone', ['all', 'shadows', 'midtones', 'highlights'])),
      how(num('toneRange', 0, 100, 50)),
    ],
  },
]

/** Kept through presets, Reset and Surprise me; drawn on top of the panel. */
export const SEED: Knob = { key: 'seed', min: 1, max: 9999, step: 1, value: 1, passive: true }

export const GLITCH_KNOBS: Knob[] = [SEED, ...GLITCH_SECTIONS.flatMap((s) => s.knobs)]
const KNOB = new Map(GLITCH_KNOBS.map((k) => [k.key, k]))

export function glitchDefaults(): KnobValues {
  return Object.fromEntries(GLITCH_KNOBS.map((k) => [k.key, k.value]))
}

export const newSeed = (): number => 1 + Math.floor(Math.random() * SEED.max)

/** Whether the panel shows this knob with these values. */
export function glitchKnobVisible(k: Knob, v: KnobValues): boolean {
  if (k.parent && v[k.parent] === KNOB.get(k.parent)!.value) return false
  if (k.key === 'lostFill') return v.lost! > 0
  if (k.key === 'areaSize') return v.area! < 100
  if (k.key === 'toneRange') return v.tone! > 0
  if (k.key === 'bytesBand') return v.bytesArea! < 100 || v.byteSlip! > 0
  return true
}

/** Whether these settings leave the picture as it is. */
export function glitchIsIdentity(v: KnobValues): boolean {
  if (v.opacity === 0 || v.area === 0) return true
  return GLITCH_KNOBS.every((k) => k.passive || k.parent || v[k.key] === k.value)
}

/** The size the damage is done at: the picture's own, or its longest side cut to `resolution`. */
export function glitchSize(v: KnobValues, w: number, h: number): [number, number] {
  const side = v.resolution!
  const long = Math.max(w, h)
  if (side <= 0 || side >= long) return [w, h]
  return [Math.max(1, Math.round((w * side) / long)), Math.max(1, Math.round((h * side) / long))]
}

/** Every knob of a saved layer, in its range; what is missing is at its default. */
export function glitchValues(params: Record<string, unknown>): KnobValues {
  return Object.fromEntries(
    GLITCH_KNOBS.map((k) => {
      const x = params[k.key]
      return [k.key, typeof x === 'number' && Number.isFinite(x) ? Math.min(k.max, Math.max(k.min, x)) : k.value]
    }),
  )
}

export const glitchEffective = (values: KnobValues, off: ReadonlySet<string>): KnobValues => effectiveValues(GLITCH_SECTIONS, values, off)

// ---- presets -----------------------------------------------------------------

export const GLITCH_PRESETS = {
  brokenJpeg: { compression: 93, chroma: 2, corruption: 34, dmgLength: 38, detailLoss: 55, drift: 22, colorDrift: 70, slip: 25, scramble: 20, lost: 0, bleed: 18 },
  bitRot: { compression: 70, chroma: 1, corruption: 72, dmgLength: 22, detailLoss: 25, drift: 45, colorDrift: 60, slip: 55, scramble: 55, lost: 14 },
  macroblocks: { compression: 97, blockSize: 2, chroma: 2, starve: 75, corruption: 22, dmgLength: 20, detailLoss: 90, drift: 12, colorDrift: 30, slip: 10, scramble: 0, lost: 20, lostFill: 3 },
  datamosh: { mosh: 72, moshDist: 170, moshAngle: -20, moshTurn: 45, moshFrames: 14, moshBlock: 1, moshClump: 55, moshResidual: 35, compression: 78, chroma: 1 },
  lostStream: { compression: 88, blockSize: 2, chroma: 1, corruption: 58, dmgLength: 48, detailLoss: 70, drift: 10, colorDrift: 15, slip: 20, scramble: 10, lost: 60, lostFill: 2, mosh: 35, moshDist: 90 },
  deepFried: { compression: 95, chroma: 2, acGain: 1.7, fry: 80, saturation: 70, noise: 14, noiseSize: 2 },
  brokenTable: { compression: 30, breaking: 12, maxRandom: 230, chroma: 1, acGain: 1.2 },
  acidOverflow: { compression: 60, breaking: 5, maxRandom: 120, acGain: 1.6, overflow: 1, mismatch: 20 },
  meltedPixels: { sort: 85, sortLength: 620, sortLow: 22, sortHigh: 88, sortDir: 2, compression: 40 },
  wrongProgram: { byteSlip: 60, bytesBand: 26, skew: 6, interlace: 8, bits: 5, xor: 0, bitShift: 0, tear: 30, tearSize: 14, tearShift: 22 },
  badCable: { split: 9, bleed: 60, chromaX: 14, noise: 22, dropouts: 26, scanlines: 28, wobble: 18, ghost: 30, ghostDist: 26, saturation: 25 },
  tinyFile: { resolution: 300, compression: 88, chroma: 1, corruption: 24, dmgLength: 30, detailLoss: 40, drift: 20, colorDrift: 55, slip: 20, lost: 0 },
  shreds: { tear: 48, tearSize: 44, tearShift: 14, swap: 26, swapSize: 60, stutter: 28, split: 14, compression: 72 },
  oldCamera: { resolution: 320, resUp: 1, compression: 90, blockSize: 1, chroma: 3, chromaEdges: 1, bits: 6, noise: 9, noiseSize: 2, saturation: -15, starve: 35 },
  meltdown: { compression: 90, blockSize: 2, chroma: 2, breaking: 4, maxRandom: 110, corruption: 66, slip: 60, scramble: 45, lost: 16, lostFill: 4, mosh: 40, moshDist: 200, tear: 34, split: 10, sort: 35, sortDir: 2, overflow: 1 },
} satisfies Record<string, KnobValues>

export type GlitchPreset = keyof typeof GLITCH_PRESETS
export const GLITCH_PRESET_IDS = Object.keys(GLITCH_PRESETS) as GlitchPreset[]

export function glitchPreset(id: GlitchPreset, seed: number): KnobValues {
  return { ...glitchDefaults(), ...GLITCH_PRESETS[id], seed }
}

/** The preset these values are, whatever the seed. */
export function glitchPresetOf(v: KnobValues): GlitchPreset | null {
  return GLITCH_PRESET_IDS.find((id) => {
    const p = glitchPreset(id, v.seed!)
    return GLITCH_KNOBS.every((k) => p[k.key] === v[k.key])
  }) ?? null
}

/** Surprise me: a few kinds of damage at random, each with its own settings. */
export function glitchSurprise(random: () => number = Math.random): KnobValues {
  const v = glitchDefaults()
  v.seed = 1 + Math.floor(random() * SEED.max)
  const between = (a: number, b: number): number => a + (b - a) * random()
  const set = (key: string, share: number): void => {
    const k = KNOB.get(key)!
    v[key] = Number((Math.round((k.min + (k.max - k.min) * share) / k.step) * k.step).toFixed(2))
  }
  const any = (key: string): void => set(key, random())
  // The driver of each kind and how far it may go; its own knobs follow freely.
  const kinds: [string[], () => void][] = [
    [['corruption'], () => { set('corruption', between(0.2, 0.8)); for (const k of ['dmgLength', 'detailLoss', 'drift', 'colorDrift', 'slip', 'scramble']) any(k); set('lost', between(0, 0.4)); any('lostFill') }],
    [['quant'], () => { v.breaking = Math.round(between(2, 14)); v.maxRandom = Math.round(between(60, 255)); if (random() < 0.4) v.overflow = 1 }],
    [['mosh'], () => { set('mosh', between(0.3, 0.9)); set('moshDist', between(0.05, 0.6)); for (const k of ['moshAngle', 'moshTurn', 'moshFrames', 'moshBlock', 'moshClump', 'moshResidual']) any(k) }],
    [['tear'], () => { set('tear', between(0.2, 0.8)); set('tearSize', between(0.01, 0.4)); set('tearShift', between(0.05, 0.4)); if (random() < 0.5) { set('swap', between(0.15, 0.6)); set('swapSize', between(0.03, 0.5)) } if (random() < 0.4) set('stutter', between(0.2, 0.7)) }],
    [['sort'], () => { set('sort', between(0.3, 1)); set('sortLength', between(0.05, 0.6)); v.sortLow = Math.round(between(5, 45)); v.sortHigh = Math.round(between(60, 100)); any('sortDir') }],
    [['color'], () => { if (random() < 0.7) { set('split', between(0.02, 0.2)); any('splitAngle') } if (random() < 0.5) set('bleed', between(0.05, 0.4)); if (random() < 0.4) v.chromaX = Math.round(between(-60, 60)); if (random() < 0.25) any('channels'); if (random() < 0.3) set('fry', between(0.2, 0.8)) }],
    [['bytes'], () => { set('byteSlip', between(0.2, 0.8)); set('bytesBand', between(0.02, 0.3)); if (random() < 0.4) v.bits = Math.round(between(2, 6)); if (random() < 0.3) v.interlace = Math.round(between(-30, 30)) }],
    [['signal'], () => { if (random() < 0.6) set('noise', between(0.05, 0.4)); if (random() < 0.5) set('dropouts', between(0.1, 0.5)); if (random() < 0.5) set('wobble', between(0.03, 0.3)); if (random() < 0.4) set('scanlines', between(0.1, 0.5)) }],
  ]
  if (random() < 0.3) v.resolution = Math.round(between(20, 90)) * 10
  // Nearly always a compressed file underneath: that is what gets damaged.
  if (random() < 0.85) {
    set('compression', between(0.45, 0.97))
    v.blockSize = random() < 0.65 ? 1 : 2
    any('chroma')
    if (random() < 0.3) set('starve', between(0.2, 0.9))
  }
  const count = 2 + Math.floor(random() * 2)
  for (let i = 0; i < count; i++) kinds.splice(Math.floor(random() * kinds.length), 1)[0]![1]()
  return v
}

// ---- the codec ---------------------------------------------------------------

/** The example tables of the JPEG standard (ITU T.81, Annex K), row by row. */
const LUMA_TABLE = [
  16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56, 14, 17, 22, 29, 51, 87, 80, 62,
  18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113, 92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
]
const CHROMA_TABLE = [
  17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99, 47, 66, 99, 99, 99, 99, 99, 99,
  ...new Array<number>(32).fill(99),
]

/** Place in the file (zigzag) to place in the table (row by row). */
export const ZIGZAG: number[] = (() => {
  const cells = Array.from({ length: 64 }, (_, i) => ({ i, x: i % 8, y: i >> 3 }))
  cells.sort((a, b) => a.x + a.y - (b.x + b.y) || ((a.x + a.y) % 2 ? a.y - b.y : a.x - b.x))
  return cells.map((c) => c.i)
})()

export function randomFrom(seed: number): () => number {
  let a = (Math.imul(seed, 0x9e3779b1) ^ 0x5bf03635) >>> 0
  return () => {
    a = (a + 0x6d2b79f5) >>> 0
    let x = Math.imul(a ^ (a >>> 15), a | 1)
    x ^= x + Math.imul(x ^ (x >>> 7), x | 61)
    return ((x ^ (x >>> 14)) >>> 0) / 4294967296
  }
}

function scaled(table: number[], compression: number): number[] {
  const quality = Math.max(1, 100 - compression)
  const s = quality < 50 ? 5000 / quality : 200 - 2 * quality
  return table.map((q) => Math.min(255, Math.max(1, Math.floor((q * s + 50) / 100))))
}

/** 8 x 8 entries of (encoder luma, decoder luma, encoder chroma, decoder chroma). */
export function quantTables(v: KnobValues): Float32Array {
  const balance = v.chromaLuma!
  const enc = [scaled(LUMA_TABLE, v.compression! * (1 - Math.max(0, balance))), scaled(CHROMA_TABLE, v.compression! * (1 + Math.min(0, balance)))]
  const dec = enc.map((q) => {
    const out = [...q]
    // The decoder reads the table from the wrong end; the first entry holds, or
    // the whole picture would only turn brighter.
    const m = v.mismatch! / 100
    if (m > 0) for (let z = 1; z < 64; z++) out[ZIGZAG[z]!] = q[ZIGZAG[z]!]! + (q[ZIGZAG[64 - z]!]! - q[ZIGZAG[z]!]!) * m
    return out
  })
  const random = randomFrom(v.seed! + 7919)
  for (let i = 0; i < v.breaking!; i++) {
    const plane = random() < (1 + balance) / 2 ? 1 : 0
    // Never the first entry: that one only makes everything brighter (Entry to change reaches it).
    const at = 1 + Math.floor(random() * 63)
    dec[plane]![at] = 1 + Math.floor(random() * v.maxRandom!)
  }
  if (v.qtcPos! >= 0) {
    for (const plane of [0, 1]) if (v.qtcTarget === 0 || v.qtcTarget === plane + 1) dec[plane]![ZIGZAG[v.qtcPos!]!] = v.qtcValue!
  }
  const out = new Float32Array(256)
  for (let i = 0; i < 64; i++) out.set([enc[0]![i]!, dec[0]![i]!, enc[1]![i]!, dec[1]![i]!], i * 4)
  return out
}

export interface Damage {
  cols: number
  rows: number
  /** Per block: brightness, blue and red it is off by; 0 whole, 1 damaged, 2 lost. */
  shift: Float32Array
  /** Per block: column and row its data comes from; which scramble (0 none); unused. */
  from: Float32Array
}

/**
 * The walk through the damaged stream. A broken bit makes the decoder lose its
 * place: brightness and colour are kept as differences from the block before,
 * so everything after the bit is off by the same amount, and blocks land some
 * places away from their own, until the damage ends.
 */
export function walkStream(v: KnobValues, cols: number, rows: number): Damage {
  const total = cols * rows
  const shift = new Float32Array(total * 4)
  const from = new Float32Array(total * 4)
  const random = randomFrom(v.seed!)
  const either = (): number => random() * 2 - 1
  const down = v.scan === 1
  const line = down ? rows : cols
  const place = (i: number): number => (down ? (i % rows) * cols + Math.floor(i / rows) : i)
  const first = Math.floor((Math.min(v.dmgStart!, v.dmgEnd!) / 100) * total)
  const last = Math.ceil((Math.max(v.dmgStart!, v.dmgEnd!) / 100) * total)
  const chance = ((v.corruption! / 100) ** 1.5 * 1.5) / line
  const mean = 1 + (v.dmgLength! / 100) ** 2 * line * 6
  const repeat = LOST_FILLS[v.lostFill!] === 'repeat'
  // A little damage is still damage: one broken bit for certain, early on.
  const sure = first + Math.floor(random() * Math.max(1, (last - first) / 3))
  let run = 0
  let lost = 0
  let [y, cb, cr, slip, scramble, good] = [0, 0, 0, 0, 0, first]
  for (let i = 0; i < total; i++) {
    if (i >= first && i < last && (random() < chance || i === sure)) {
      const length = Math.max(1, Math.round(-Math.log(1 - random()) * mean))
      run = Math.max(run, length)
      const [d, c] = [v.drift! / 100, v.colorDrift! / 100]
      y = Math.max(-0.9, Math.min(0.9, y + either() * d * 0.8))
      cb = Math.max(-0.5, Math.min(0.5, cb + either() * c * 0.6))
      cr = Math.max(-0.5, Math.min(0.5, cr + either() * c * 0.6))
      if (random() < 0.7) slip += Math.round((either() * v.slip! * line) / 220)
      if (random() < v.scramble! / 100) scramble = 1 + Math.floor(random() * 4000)
      if (random() < v.lost! / 100) lost = Math.max(1, Math.round(length * (0.3 + 0.7 * random())))
    }
    if (i >= last) run = lost = 0
    if (run <= 0) {
      y = cb = cr = slip = scramble = 0
      lost = 0
    }
    const at = place(i) * 4
    let source = run > 0 ? (((i - slip) % total) + total) % total : i
    let state = run > 0 ? 1 : 0
    if (lost > 0) {
      if (repeat) source = good
      else state = 2
      lost--
    } else good = source
    const cell = place(source)
    shift[at] = y
    shift[at + 1] = cb
    shift[at + 2] = cr
    shift[at + 3] = state
    from[at] = cell % cols
    from[at + 1] = Math.floor(cell / cols)
    from[at + 2] = scramble
    if (run > 0) run--
  }
  return { cols, rows, shift, from }
}

// The Filter menu: which filters exist, how they are grouped, and the knobs
// each one shows. The pixels are done in Rust (mory_tools::editor::filters);
// the kinds and field names mirror its serde enum (EditorFilter in types.ts).

import type { EditorFilter } from '../../../lib/types'

export type FilterKind = EditorFilter['kind']

export type FilterParam =
  | { key: string; type: 'number'; min: number; max: number; step: number; value: number; track?: string; dial?: boolean }
  | { key: string; type: 'bool'; value: boolean }
  /** One of `options` (labels `editor.param.<key>.<option>`), sent as its index. */
  | { key: string; type: 'choice'; options: string[]; value: number }

export interface FilterDef {
  kind: FilterKind
  group: 'blur' | 'distort' | 'pixelate' | 'sharpen' | 'noise' | 'stylize' | 'adjust'
  params: FilterParam[]
  /** False: not offered as an effect layer (author, mory3: Fragment, Tiles, Emboss). */
  layer?: false
}

const num = (key: string, min: number, max: number, step: number, value: number, track?: string): FilterParam => ({
  key,
  type: 'number',
  min,
  max,
  step,
  value,
  track,
})

/** Scales drawn under the Hue / Saturation sliders, as in Photoshop: what each end does. */
const HUE_TRACK = 'linear-gradient(to right, #f00, #ff0, #0f0, #0ff, #00f, #f0f, #f00)'
const SATURATION_TRACK = 'linear-gradient(to right, #808080, #f00)'
const LIGHTNESS_TRACK = 'linear-gradient(to right, #000, #808080, #fff)'

export const FILTERS: FilterDef[] = [
  { kind: 'gaussianBlur', group: 'blur', params: [num('radius', 0.5, 250, 0.5, 5)] },
  { kind: 'motionBlur', group: 'blur', params: [num('angle', -180, 180, 1, 0), num('distance', 1, 500, 1, 20)] },
  { kind: 'twirl', group: 'distort', params: [num('angle', -999, 999, 1, 120), num('radius', 0.05, 3, 0.01, 0.8)] },
  { kind: 'spherize', group: 'distort', params: [num('amount', -1, 1, 0.01, 0.6), num('radius', 0.05, 3, 0.01, 1)] },
  { kind: 'pixelate', group: 'pixelate', params: [num('cell', 2, 200, 1, 10)] },
  { kind: 'crystallize', group: 'pixelate', params: [num('cell', 3, 300, 1, 10)] },
  { kind: 'mezzotint', group: 'pixelate', params: [num('amount', 0.01, 1, 0.01, 1)] },
  { kind: 'pointillize', group: 'pixelate', params: [num('cell', 3, 300, 1, 6)] },
  { kind: 'fragment', group: 'pixelate', params: [num('distance', 1, 200, 1, 4)], layer: false },
  { kind: 'sharpen', group: 'sharpen', params: [num('amount', 0.1, 10, 0.1, 1), num('radius', 0.5, 50, 0.5, 1.5)] },
  {
    kind: 'addNoise',
    group: 'noise',
    params: [num('amount', 0.01, 1, 0.01, 0.15), { key: 'mono', type: 'bool', value: false }],
  },
  {
    kind: 'wind',
    group: 'stylize',
    // The angle has a round dial beside its slider (author, 2026-11-08).
    params: [
      num('strength', 1, 300, 1, 30),
      // How many edges the wind catches (author, 2.7.2: Photoshop's is denser).
      num('frequency', 1, 100, 1, 80),
      { ...num('angle', 0, 359, 1, 0), dial: true } as FilterParam,
    ],
  },
  { kind: 'findEdges', group: 'stylize', params: [] },
  {
    kind: 'diffuse',
    group: 'stylize',
    params: [{ key: 'mode', type: 'choice', options: ['normal', 'darkenOnly', 'lightenOnly'], value: 0 }],
  },
  {
    kind: 'tiles',
    group: 'stylize',
    params: [
      num('count', 1, 99, 1, 10),
      num('offset', 1, 99, 1, 10),
      { key: 'fill', type: 'choice', options: ['background', 'foreground', 'inverse', 'original'], value: 0 },
    ],
    layer: false,
  },
  { kind: 'solarize', group: 'stylize', params: [] },
  {
    kind: 'emboss',
    group: 'stylize',
    params: [num('angle', -180, 180, 1, 135), num('height', 1, 100, 1, 3), num('amount', 1, 500, 1, 100)],
    layer: false,
  },
  { kind: 'brightnessContrast', group: 'adjust', params: [num('brightness', -1, 1, 0.01, 0), num('contrast', -1, 1, 0.01, 0)] },
  {
    kind: 'hueSaturation',
    group: 'adjust',
    params: [
      num('hue', -180, 180, 1, 0, HUE_TRACK),
      num('saturation', -1, 1, 0.01, 0, SATURATION_TRACK),
      num('lightness', -1, 1, 0.01, 0, LIGHTNESS_TRACK),
    ],
  },
  { kind: 'posterize', group: 'adjust', params: [num('levels', 2, 32, 1, 4)] },
  { kind: 'threshold', group: 'adjust', params: [num('level', 1, 255, 1, 128)] },
  { kind: 'invert', group: 'adjust', params: [] },
  { kind: 'desaturate', group: 'adjust', params: [] },
]

// The knob values last applied per filter (author, 2.7.2: "I set pixelate
// to 50 and applied it; on the next picture Pixelate should open at 50").
// Kept until the program closes; a newer Apply replaces them.
const remembered = new Map<string, Record<string, number | boolean>>()

/** The values a filter opens with: the last applied ones, else the defaults. */
export function startValues(def: FilterDef): Record<string, number | boolean> {
  const last = remembered.get(def.kind)
  return Object.fromEntries(def.params.map((p) => [p.key, last?.[p.key] ?? p.value]))
}

/** Remembers the values of an applied filter (not the noise seed). */
export function rememberValues(def: FilterDef, values: Record<string, number | boolean>): void {
  remembered.set(def.kind, Object.fromEntries(def.params.map((p) => [p.key, values[p.key] ?? p.value])))
}

/** Main and second colour, for filters that paint with them (Tiles). */
export interface FilterColors {
  primary: [number, number, number]
  secondary: [number, number, number]
}

/** The serde value for Rust from a definition and the knob values. */
export function buildFilter(def: FilterDef, values: Record<string, number | boolean>, colors?: FilterColors): EditorFilter {
  const out: Record<string, unknown> = { kind: def.kind }
  for (const p of def.params) out[p.key] = values[p.key] ?? p.value
  // Noise keeps one seed for a dialog or layer (else every slider step reshuffles it).
  if (def.kind === 'addNoise') out.seed = typeof values.seed === 'number' ? values.seed : Math.floor(Math.random() * 0xffffffff)
  if (def.kind === 'tiles' && colors) {
    out.foreground = [...colors.primary]
    out.background = [...colors.secondary]
  }
  return out as unknown as EditorFilter
}

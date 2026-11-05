// The Filter menu: which filters exist, how they are grouped, and the knobs
// each one shows. The pixels are done in Rust (mory_tools::editor::filters);
// the kinds and field names mirror its serde enum (EditorFilter in types.ts).

import type { EditorFilter } from '../../../lib/types'

export type FilterKind = EditorFilter['kind']

export type FilterParam =
  | { key: string; type: 'number'; min: number; max: number; step: number; value: number }
  | { key: string; type: 'bool'; value: boolean }

export interface FilterDef {
  kind: FilterKind
  group: 'blur' | 'distort' | 'pixelate' | 'sharpen' | 'noise' | 'adjust'
  params: FilterParam[]
}

const num = (key: string, min: number, max: number, step: number, value: number): FilterParam => ({
  key,
  type: 'number',
  min,
  max,
  step,
  value,
})

export const FILTERS: FilterDef[] = [
  { kind: 'gaussianBlur', group: 'blur', params: [num('radius', 0.5, 250, 0.5, 5)] },
  { kind: 'motionBlur', group: 'blur', params: [num('angle', -180, 180, 1, 0), num('distance', 1, 500, 1, 20)] },
  { kind: 'twirl', group: 'distort', params: [num('angle', -9999, 9999, 1, 120), num('radius', 0.05, 3, 0.01, 0.8)] },
  { kind: 'spherize', group: 'distort', params: [num('amount', -1, 1, 0.01, 0.6)] },
  { kind: 'pixelate', group: 'pixelate', params: [num('cell', 2, 200, 1, 10)] },
  { kind: 'sharpen', group: 'sharpen', params: [num('amount', 0.1, 10, 0.1, 1), num('radius', 0.5, 50, 0.5, 1.5)] },
  {
    kind: 'addNoise',
    group: 'noise',
    params: [num('amount', 0.01, 1, 0.01, 0.15), { key: 'mono', type: 'bool', value: false }],
  },
  { kind: 'brightnessContrast', group: 'adjust', params: [num('brightness', -1, 1, 0.01, 0), num('contrast', -1, 1, 0.01, 0)] },
  {
    kind: 'hueSaturation',
    group: 'adjust',
    params: [num('hue', -180, 180, 1, 0), num('saturation', -1, 1, 0.01, 0), num('lightness', -1, 1, 0.01, 0)],
  },
  { kind: 'posterize', group: 'adjust', params: [num('levels', 2, 32, 1, 4)] },
  { kind: 'threshold', group: 'adjust', params: [num('level', 1, 255, 1, 128)] },
  { kind: 'invert', group: 'adjust', params: [] },
  { kind: 'desaturate', group: 'adjust', params: [] },
]

/** The serde value for Rust from a definition and the knob values. */
export function buildFilter(def: FilterDef, values: Record<string, number | boolean>): EditorFilter {
  const out: Record<string, number | boolean | string> = { kind: def.kind }
  for (const p of def.params) out[p.key] = values[p.key] ?? p.value
  if (def.kind === 'addNoise') out.seed = Math.floor(Math.random() * 0xffffffff)
  return out as unknown as EditorFilter
}

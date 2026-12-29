// An effect layer whose settings fill the right column of the Editor while it
// is edited: Camera Raw and Glitchery. The Editor keeps the values, the steps
// of undo and the layer; this is what differs between the two.

import type { RawCurves } from './rawcurve'

export type KnobValues = Record<string, number>
export type Histogram = [Uint32Array, Uint32Array, Uint32Array]

export interface Knob {
  key: string
  min: number
  max: number
  step: number
  value: number
  track?: string
  /** Shown only while this knob is not at its default. */
  parent?: string
  /** Not a slider: the value is an index in this list. */
  options?: readonly string[]
  /** Where the names of `options` are, when not under the knob's own key. */
  optionNames?: string
  /** Not a slider: the value is a colour, 0xrrggbb. */
  color?: boolean
  /** Changes nothing by itself, only how the others work. */
  passive?: boolean
}

export interface KnobSection {
  id: string
  knobs: Knob[]
}

/** Switched-off sections as a number, saved with the layer's values. */
export const OFF_KEY = 'offSections'

export const offMask = (sections: readonly KnobSection[], off: ReadonlySet<string>): number =>
  sections.reduce((mask, s, i) => (off.has(s.id) ? mask | (1 << i) : mask), 0)

export const offSet = (sections: readonly KnobSection[], mask: number): Set<string> =>
  new Set(sections.filter((_, i) => mask & (1 << i)).map((s) => s.id))

/** The values with the switched-off sections back at their defaults. */
export function effectiveValues(sections: readonly KnobSection[], values: KnobValues, off: ReadonlySet<string>): KnobValues {
  if (off.size === 0) return values
  const out = { ...values }
  for (const s of sections) if (off.has(s.id)) for (const k of s.knobs) out[k.key] = k.value
  return out
}

export interface PanelEffect {
  /** The layer's `filterKind`. */
  kind: string
  /** i18n keys. */
  title: string
  noGpu: string
  sections: readonly KnobSection[]
  available: () => boolean
  defaults: () => KnobValues
  /** What a new layer opens with. */
  initial: () => KnobValues
  isIdentity: (values: KnobValues, curves: RawCurves, off: ReadonlySet<string>) => boolean
  /** Called with each result of the layer being edited (for its histogram). */
  listen: (listener: ((c: HTMLCanvasElement) => void) | null) => void
  /** Drops what the edited layer kept on the GPU. */
  release: () => void
}


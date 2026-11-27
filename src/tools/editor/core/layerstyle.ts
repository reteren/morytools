// Layer styles (author, 2026-11-26: "параметры наложения … всё то же самое,
// что в фотошопе"; D-093). A style is data on the layer; Rust draws it
// (crates/mory-tools/src/editor/style, adapted from PhotoCraft) over the
// picture beneath, the way live filters work (core/composite.ts).
//
// Numbers are in the dialog's own units, as Photoshop shows them: opacity
// 0..100, sizes and distances in px, angles in degrees. `wire.rs` reads the
// same JSON. Contour presets and effect defaults are Photoshop's, as
// PhotoCraft measured them (crates/engine-core/src/layer_style.rs).

import type { Gradient } from './gradient'
import type { Blend } from './doc.svelte'

export type EffectKind =
  | 'bevelEmboss'
  | 'stroke'
  | 'innerShadow'
  | 'innerGlow'
  | 'satin'
  | 'colorOverlay'
  | 'gradientOverlay'
  | 'patternOverlay'
  | 'outerGlow'
  | 'dropShadow'

/** In the order of Photoshop's list; those with a "+" can be added more than once. */
export const EFFECT_KINDS: EffectKind[] = ['bevelEmboss', 'stroke', 'innerShadow', 'innerGlow', 'satin', 'colorOverlay', 'gradientOverlay', 'patternOverlay', 'outerGlow', 'dropShadow']
export const MULTI_KINDS = new Set<EffectKind>(['stroke', 'innerShadow', 'colorOverlay', 'gradientOverlay', 'dropShadow'])

export interface Contour {
  name: string
  /** [input, output], both 0..1. */
  points: [number, number][]
  corners?: boolean[]
}

export interface GradientFill {
  gradient: Gradient
  style: 'linear' | 'radial' | 'angle' | 'reflected' | 'diamond'
  angle: number
  /** 10..150 %. */
  scale: number
  reverse: boolean
  /** Align with Layer. */
  align: boolean
}

/** Fill Type of a stroke or a glow. */
export interface Paint {
  fill: 'color' | 'gradient' | 'pattern'
  color: string
  gradient: GradientFill
  pattern: string
  patternScale: number
}

interface Common {
  /** Unique within the layer: the dialog's row and History follow it. */
  uid: number
  enabled: boolean
  blend: Blend
  opacity: number
}

export interface ShadowFx extends Common {
  kind: 'dropShadow' | 'innerShadow'
  color: string
  angle: number
  useGlobalLight: boolean
  distance: number
  /** Spread (drop) or Choke (inner), 0..100. */
  spread: number
  size: number
  contour: Contour
  antiAlias: boolean
  noise: number
  knocksOut: boolean
}

export interface GlowFx extends Common, Paint {
  kind: 'outerGlow' | 'innerGlow'
  technique: 'softer' | 'precise'
  source: 'edge' | 'center'
  spread: number
  size: number
  contour: Contour
  antiAlias: boolean
  range: number
  jitter: number
  noise: number
}

export interface StrokeFx extends Common, Paint {
  kind: 'stroke'
  size: number
  position: 'outside' | 'inside' | 'center'
  overprint: boolean
}

export interface SatinFx extends Common {
  kind: 'satin'
  color: string
  angle: number
  distance: number
  size: number
  contour: Contour
  antiAlias: boolean
  invert: boolean
}

export interface ColorOverlayFx extends Common {
  kind: 'colorOverlay'
  color: string
}

export interface GradientOverlayFx extends Common, GradientFill {
  kind: 'gradientOverlay'
}

export interface PatternOverlayFx extends Common {
  kind: 'patternOverlay'
  pattern: string
  scale: number
  angle: number
  link: boolean
}

export interface BevelFx extends Common {
  kind: 'bevelEmboss'
  style: 'outer' | 'inner' | 'emboss' | 'pillow' | 'stroke'
  technique: 'smooth' | 'chiselHard' | 'chiselSoft'
  depth: number
  direction: 'up' | 'down'
  size: number
  soften: number
  angle: number
  altitude: number
  useGlobalLight: boolean
  glossContour: Contour
  glossAntiAlias: boolean
  highlightBlend: Blend
  highlightColor: string
  highlightOpacity: number
  shadowBlend: Blend
  shadowColor: string
  shadowOpacity: number
  contourOn: boolean
  contour: Contour
  contourAntiAlias: boolean
  contourRange: number
  textureOn: boolean
  texture: string
  textureScale: number
  textureDepth: number
  textureInvert: boolean
  textureLink: boolean
}

export type Effect = ShadowFx | GlowFx | StrokeFx | SatinFx | ColorOverlayFx | GradientOverlayFx | PatternOverlayFx | BevelFx

/** Blend If: [black low, black high, white low, white high], 0..255. */
export type BlendRange = [number, number, number, number]
export const FULL_RANGE: BlendRange = [0, 0, 255, 255]

export interface LayerStyle {
  /** The fx eye: all effects on or off. */
  enabled: boolean
  /** Advanced Blending, 0..100. */
  fillOpacity: number
  channels: [boolean, boolean, boolean]
  blendInterior: boolean
  transparencyShapes: boolean
  /** Gray, Red, Green, Blue; each [this layer, underlying layer]. */
  blendIf: [BlendRange, BlendRange][]
  /** First listed is on top, as in the dialog. */
  effects: Effect[]
}

export interface GlobalLight {
  angle: number
  altitude: number
}

export const DEFAULT_LIGHT: GlobalLight = { angle: 120, altitude: 30 }

// ---- contours --------------------------------------------------------------------

type Pt = [number, number, boolean]

/** Photoshop's default contour picker, its curves as PhotoCraft measured them in Photoshop 27.11. */
const CONTOUR_TABLE: [string, Pt[]][] = [
  ['Linear', [[0, 0, false], [1, 1, false]]],
  ['Cone', [[0, 0, false], [0.172, 0.477, true], [0.195, 0.555, true], [0.266, 0.711, true], [0.383, 0.922, true], [0.43, 0.969, true], [0.477, 0.992, true], [0.523, 0.992, true], [0.57, 0.969, true], [0.664, 0.859, true], [0.703, 0.789, true], [0.742, 0.711, true], [0.836, 0.477, true], [0.859, 0.398, true], [0.914, 0.266, true], [0.945, 0.156, true], [0.977, 0.078, true], [1, 0, false]]],
  ['Cone - Inverted', [[0, 1, false], [0.031, 0.922, true], [0.07, 0.789, true], [0.172, 0.523, true], [0.195, 0.445, true], [0.266, 0.289, true], [0.383, 0.078, true], [0.43, 0.031, true], [0.477, 0.008, true], [0.523, 0.008, true], [0.57, 0.031, true], [0.664, 0.141, true], [0.703, 0.211, true], [0.742, 0.289, true], [0.836, 0.523, true], [0.859, 0.602, true], [0.914, 0.734, true], [0.945, 0.844, true], [0.977, 0.922, true], [1, 1, false]]],
  ['Cove - Deep', [[0, 0.258, false], [0.344, 0.289, true], [0.383, 0.297, true], [0.477, 0.352, true], [0.57, 0.43, true], [0.617, 0.484, true], [0.664, 0.57, true], [0.703, 0.711, true], [0.742, 0.906, true], [0.773, 1, true], [1, 1, false]]],
  ['Cove - Shallow', [[0, 0, false], [0.008, 0.164, true], [0.016, 0.477, true], [0.039, 0.508, true], [0.172, 0.57, true], [0.305, 0.688, true], [0.344, 0.734, true], [0.477, 0.945, true], [0.523, 1, true], [1, 1, false]]],
  ['Gaussian', [[0, 0, false], [0.117, 0.023, true], [0.172, 0.055, true], [0.234, 0.117, true], [0.305, 0.234, true], [0.383, 0.414, true], [0.523, 0.688, true], [0.617, 0.812, true], [0.703, 0.891, true], [0.805, 0.953, true], [1, 1, false]]],
  ['Half Round', [[0, 0, false], [0.07, 0.18, true], [0.195, 0.445, true], [0.266, 0.555, true], [0.383, 0.703, true], [0.523, 0.828, true], [0.617, 0.883, true], [0.773, 0.945, true], [1, 1, false]]],
  ['Ring', [[0, 0, false], [0.031, 0.078, true], [0.039, 0.117, true], [0.117, 0.383, true], [0.172, 0.609, true], [0.195, 0.734, true], [0.266, 0.953, true], [0.305, 1, true], [0.344, 0.992, true], [0.383, 0.922, true], [0.43, 0.805, true], [0.477, 0.641, true], [0.57, 0.281, true], [0.617, 0.141, true], [0.664, 0.055, true], [0.703, 0.016, true], [0.742, 0.016, true], [0.773, 0.062, true], [0.836, 0.234, true], [0.859, 0.344, true], [0.891, 0.445, true], [0.914, 0.547, true], [0.945, 0.734, true], [0.977, 0.875, true], [1, 1, false]]],
  ['Ring - Double', [[0, 0, false], [0.055, 0.086, true], [0.094, 0.172, true], [0.117, 0.242, true], [0.172, 0.477, true], [0.195, 0.625, true], [0.266, 0.891, true], [0.305, 0.945, true], [0.344, 0.891, true], [0.383, 0.695, true], [0.43, 0.367, true], [0.477, 0.07, true], [0.523, 0.047, true], [0.57, 0.32, true], [0.617, 0.648, true], [0.664, 0.867, true], [0.703, 0.93, true], [0.742, 0.852, true], [0.773, 0.641, true], [0.805, 0.375, true], [0.836, 0.156, true], [0.859, 0.031, true], [0.891, 0.023, true], [0.914, 0.109, true], [0.977, 0.703, true], [0.984, 0.82, true], [1, 1, false]]],
  ['Rolling Slope - Descending', [[0, 1, false], [0.008, 1, true], [0.031, 0.93, true], [0.039, 0.883, true], [0.07, 0.758, true], [0.141, 0.539, true], [0.195, 0.406, true], [0.266, 0.352, true], [0.305, 0.352, true], [0.523, 0.57, true], [0.57, 0.602, true], [0.617, 0.617, true], [0.703, 0.602, true], [0.742, 0.562, true], [0.836, 0.391, true], [0.914, 0.211, true], [0.945, 0.109, true], [0.977, 0.039, true], [0.984, 0.008, true], [1, 0, false]]],
  ['Rounded Steps', [[0, 0.234, false], [0.031, 0.305, true], [0.039, 0.336, true], [0.094, 0.43, true], [0.141, 0.477, true], [0.234, 0.492, true], [0.266, 0.516, true], [0.305, 0.602, true], [0.344, 0.664, true], [0.383, 0.711, true], [0.477, 0.734, true], [0.523, 0.797, true], [0.57, 0.898, true], [0.617, 0.953, true], [0.664, 0.984, true], [0.773, 0.984, true], [0.836, 0.906, true], [0.891, 0.891, true], [0.914, 0.898, true], [1, 1, false]]],
  ['Sawtooth 1', [[0, 0, false], [0.031, 0.047, true], [0.195, 0.375, true], [0.266, 0.492, true], [0.477, 0.047, true], [0.523, 0.055, true], [0.742, 0.469, true], [0.773, 0.445, true], [0.914, 0.18, true], [0.945, 0.102, true], [1, 0, false]]],
]

export const CONTOURS: Contour[] = CONTOUR_TABLE.map(([name, pts]) => ({ name, points: pts.map((p) => [p[0], p[1]]), corners: pts.map((p) => p[2]) }))
export const LINEAR: Contour = CONTOURS[0]!

/** The contour's output at `t` (straight segments: every preset's inner point is a corner). */
export function contourAt(c: Contour, t: number): number {
  const p = c.points
  if (p.length < 2) return t
  if (t <= p[0]![0]) return p[0]![1]
  for (let i = 1; i < p.length; i++) {
    const a = p[i - 1]!
    const b = p[i]!
    if (t <= b[0]) return b[0] <= a[0] ? b[1] : a[1] + ((b[1] - a[1]) * (t - a[0])) / (b[0] - a[0])
  }
  return p[p.length - 1]![1]
}

// ---- defaults --------------------------------------------------------------------

const BLACK_WHITE: Gradient = {
  colorStops: [
    { position: 0, color: [0, 0, 0] },
    { position: 1, color: [255, 255, 255] },
  ],
  opacityStops: [
    { position: 0, alpha: 1 },
    { position: 1, alpha: 1 },
  ],
}

const COLOR_FADE = (color: [number, number, number]): Gradient => ({
  colorStops: [
    { position: 0, color },
    { position: 1, color },
  ],
  opacityStops: [
    { position: 0, alpha: 1 },
    { position: 1, alpha: 0 },
  ],
})

function gradientFill(gradient: Gradient): GradientFill {
  return { gradient: structuredClone(gradient), style: 'linear', angle: 90, scale: 100, reverse: false, align: true }
}

function paint(color: string, gradient: Gradient): Paint {
  return { fill: 'color', color, gradient: gradientFill(gradient), pattern: '', patternScale: 100 }
}

let uidSerial = 1

/** A fresh uid for an effect (rows, History). */
export function nextUid(): number {
  return uidSerial++
}

const DEFAULTS_KEY = 'morytools.editor.fxDefaults'

/** Make Default: the settings an effect of this kind starts from from now on. */
export function makeDefault(e: Effect): void {
  try {
    const all = JSON.parse(localStorage.getItem(DEFAULTS_KEY) ?? '{}') as Record<string, unknown>
    const { uid: _uid, enabled: _enabled, ...rest } = JSON.parse(JSON.stringify(e)) as Effect
    all[e.kind] = rest
    localStorage.setItem(DEFAULTS_KEY, JSON.stringify(all))
  } catch {
    // Storage off: the factory settings stay.
  }
}

function userDefault(kind: EffectKind): Partial<Effect> {
  try {
    const all = JSON.parse(localStorage.getItem(DEFAULTS_KEY) ?? '{}') as Record<string, Partial<Effect>>
    const d = all[kind]
    return d && typeof d === 'object' ? d : {}
  } catch {
    return {}
  }
}

/** A new effect of `kind`: Photoshop's factory settings, or the user's own after Make Default. */
export function newEffect(kind: EffectKind): Effect {
  return { ...factoryEffect(kind), ...userDefault(kind), kind } as Effect
}

/** Photoshop's factory settings for a new effect of `kind`. */
export function factoryEffect(kind: EffectKind): Effect {
  const uid = nextUid()
  const lin = structuredClone(LINEAR)
  switch (kind) {
    case 'dropShadow':
    case 'innerShadow':
      return { kind, uid, enabled: true, blend: 'multiply', opacity: 75, color: '#000000', angle: 120, useGlobalLight: true, distance: 5, spread: 0, size: 5, contour: lin, antiAlias: false, noise: 0, knocksOut: true }
    case 'outerGlow':
      return { kind, uid, enabled: true, blend: 'screen', opacity: 75, ...paint('#ffffbe', COLOR_FADE([255, 255, 190])), technique: 'softer', source: 'edge', spread: 0, size: 5, contour: lin, antiAlias: false, range: 50, jitter: 0, noise: 0 }
    case 'innerGlow':
      return { kind, uid, enabled: true, blend: 'screen', opacity: 75, ...paint('#ffffbe', COLOR_FADE([255, 255, 190])), technique: 'softer', source: 'edge', spread: 0, size: 5, contour: lin, antiAlias: false, range: 50, jitter: 0, noise: 0 }
    case 'stroke':
      return { kind, uid, enabled: true, blend: 'normal', opacity: 100, ...paint('#000000', BLACK_WHITE), size: 3, position: 'outside', overprint: false }
    case 'satin':
      return { kind, uid, enabled: true, blend: 'multiply', opacity: 50, color: '#000000', angle: 19, distance: 11, size: 14, contour: structuredClone(CONTOURS.find((c) => c.name === 'Gaussian')!), antiAlias: true, invert: true }
    case 'colorOverlay':
      return { kind, uid, enabled: true, blend: 'normal', opacity: 100, color: '#ff0000' }
    case 'gradientOverlay':
      return { kind, uid, enabled: true, blend: 'normal', opacity: 100, ...gradientFill(BLACK_WHITE) }
    case 'patternOverlay':
      return { kind, uid, enabled: true, blend: 'normal', opacity: 100, pattern: 'builtin:clouds', scale: 100, angle: 0, link: true }
    case 'bevelEmboss':
      return {
        kind, uid, enabled: true, blend: 'normal', opacity: 100,
        style: 'inner', technique: 'smooth', depth: 100, direction: 'up', size: 5, soften: 0, angle: 120, altitude: 30, useGlobalLight: true,
        glossContour: lin, glossAntiAlias: false,
        highlightBlend: 'screen', highlightColor: '#ffffff', highlightOpacity: 75,
        shadowBlend: 'multiply', shadowColor: '#000000', shadowOpacity: 75,
        contourOn: false, contour: structuredClone(LINEAR), contourAntiAlias: false, contourRange: 50,
        textureOn: false, texture: 'builtin:clouds', textureScale: 100, textureDepth: 100, textureInvert: false, textureLink: true,
      }
  }
}

export function emptyStyle(): LayerStyle {
  return { enabled: true, fillOpacity: 100, channels: [true, true, true], blendInterior: false, transparencyShapes: true, blendIf: [], effects: [] }
}

/** Whether Blend If hides anything. */
function blendIfActive(s: LayerStyle): boolean {
  return s.blendIf.some((pair) => pair.some((r) => r.some((v, i) => v !== FULL_RANGE[i])))
}

/** Whether the style changes how the layer looks (else the layer draws as plain). */
export function styleActive(s: LayerStyle | null | undefined): s is LayerStyle {
  if (!s) return false
  const fx = s.enabled && s.effects.some((e) => e.enabled)
  return fx || s.fillOpacity < 100 || s.channels.some((c) => !c) || blendIfActive(s)
}

/** Pixels the effects reach beyond the layer's pixels (as `margin()` in Rust). */
export function styleMargin(s: LayerStyle): number {
  if (!s.enabled) return 2
  let m = 0
  for (const e of s.effects) {
    if (!e.enabled) continue
    let r = 0
    if (e.kind === 'dropShadow' || e.kind === 'innerShadow') r = e.distance + e.size
    else if (e.kind === 'outerGlow' || e.kind === 'innerGlow') r = e.size
    else if (e.kind === 'stroke') r = e.size
    else if (e.kind === 'satin') r = Math.max(1, e.distance) + e.size
    else if (e.kind === 'bevelEmboss') r = e.size + e.soften
    if (Number.isFinite(r)) m = Math.max(m, r)
  }
  return Math.ceil(Math.min(512, Math.max(0, m))) + 2
}

/** What `editor_style_raw` reads (`StyleSpec` in wire.rs): the style plus the layer's mode and opacity. */
export function styleSpec(s: LayerStyle, blend: Blend, opacity: number, light: GlobalLight): string {
  return JSON.stringify({ ...s, blend, opacity: opacity * 100, light, effects: s.effects.map(({ uid: _uid, ...rest }) => rest) })
}

/** A deep copy with fresh uids (Copy / Paste Layer Style, a duplicated layer keeps its own). */
export function cloneStyle(s: LayerStyle): LayerStyle {
  const c = structuredClone($stateSnapshot(s))
  for (const e of c.effects) e.uid = nextUid()
  return c
}

/** Plain data even when `s` comes out of a Svelte state proxy. */
function $stateSnapshot<T>(s: T): T {
  return JSON.parse(JSON.stringify(s)) as T
}

/** A style read back from a project: the defaults fill whatever an older file lacks. */
export function readStyle(raw: unknown): LayerStyle | null {
  if (!raw || typeof raw !== 'object') return null
  const r = raw as Partial<LayerStyle>
  const base = emptyStyle()
  const effects: Effect[] = Array.isArray(r.effects)
    ? r.effects.filter((e): e is Effect => !!e && typeof e === 'object' && EFFECT_KINDS.includes((e as Effect).kind)).map((e) => ({ ...newEffect(e.kind), ...e, uid: nextUid() }) as Effect)
    : []
  return {
    enabled: r.enabled !== false,
    fillOpacity: typeof r.fillOpacity === 'number' ? r.fillOpacity : base.fillOpacity,
    channels: Array.isArray(r.channels) && r.channels.length === 3 ? [!!r.channels[0], !!r.channels[1], !!r.channels[2]] : base.channels,
    blendInterior: !!r.blendInterior,
    transparencyShapes: r.transparencyShapes !== false,
    blendIf: Array.isArray(r.blendIf) ? r.blendIf : [],
    effects,
  }
}

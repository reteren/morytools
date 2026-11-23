/**
 * Theme presets for the Simple design (D-072). Adapted from hive
 * (github.com/reteren/hive, app/src/theme/presets.ts, same author): the
 * Photoshop preset, Rebuffer's eleven themes brought down to five colours, and the
 * user's own themes (save, rename, duplicate, delete).
 *
 * The rule that keeps it simple: `theme` names the preset the colours came
 * from; editing any colour makes it '' (your colours, not saved yet), so the
 * colours of a named preset are always that preset's.
 */

import { blendColor, DEFAULT_THEME_COLORS, normalizeThemeColors, relativeLuminance, type ThemeColors } from './colors'

export interface ThemePreset {
  id: string
  name: string
  colors: ThemeColors
}

/** The part of `Settings.appearance` the theme editor works on. */
export interface ThemeState {
  /** Preset id, '' = unsaved colours. */
  theme: string
  colors: ThemeColors
  userThemes: ThemePreset[]
}

interface RebufferThemeSource {
  id: string
  name: string
  board: string
  surface: string
  surfaceAlpha: number
  text: string
  accent: string
}

// Rebuffer's themes as hive measured them: the board, the glass surface laid
// over it, the text and the accent. Light and Sky blue had grey and pale
// accents there (Rebuffer let the user pick the accent); here they get a
// blue that reads on a light panel.
const REBUFFER: readonly RebufferThemeSource[] = [
  { id: 'darkblue', name: 'Dark blue', board: '#0c0e13', surface: '#1e222c', surfaceAlpha: 0.82, text: '#e9ecf4', accent: '#7aa2ff' },
  { id: 'black', name: 'Black', board: '#000000', surface: '#14151c', surfaceAlpha: 0.93, text: '#eef0f6', accent: '#c2c2c2' },
  { id: 'grey', name: 'Grey', board: '#1b1b1b', surface: '#262626', surfaceAlpha: 0.84, text: '#ececec', accent: '#a6a6a6' },
  { id: 'dark-green', name: 'Dark green', board: '#0b130e', surface: '#1d2f24', surfaceAlpha: 0.82, text: '#e8f5ea', accent: '#40ac3e' },
  { id: 'dark-purple', name: 'Dark purple', board: '#14101f', surface: '#2d2244', surfaceAlpha: 0.82, text: '#efeaf8', accent: '#9630c5' },
  { id: 'ocean', name: 'Ocean', board: '#0c171a', surface: '#152930', surfaceAlpha: 0.82, text: '#e2f2f7', accent: '#3ad6d6' },
  { id: 'ember', name: 'Ember', board: '#110d0b', surface: '#231c17', surfaceAlpha: 0.82, text: '#f5ece2', accent: '#ff9e5e' },
  { id: 'wine', name: 'Wine', board: '#160d10', surface: '#2a191d', surfaceAlpha: 0.82, text: '#f7e8ec', accent: '#ff86a8' },
  { id: 'skyblue', name: 'Sky blue', board: '#e3eaf8', surface: '#ffffff', surfaceAlpha: 0.92, text: '#182a4c', accent: '#4f8fd6' },
  { id: 'light', name: 'Light', board: '#f3f4f8', surface: '#ffffff', surfaceAlpha: 1, text: '#171a21', accent: '#3563e8' },
  { id: 'paper', name: 'Paper', board: '#f7f5f0', surface: '#fffdf8', surfaceAlpha: 0.82, text: '#2a2119', accent: '#954a18' },
]

function fromRebuffer(s: RebufferThemeSource): ThemePreset {
  const base = blendColor(s.surface, s.board, s.surfaceAlpha)
  const light = relativeLuminance(s.board) > 0.5
  return {
    id: s.id,
    name: s.name,
    // Work areas are the board itself on a dark theme and a shade below it on
    // a light one, so the white panels still frame them.
    colors: { base, accent: s.accent, text: s.text, board: s.board, work: light ? blendColor('#000000', s.board, 0.03) : s.board },
  }
}

export const BUILTIN_PRESETS: readonly ThemePreset[] = [
  { id: 'photoshop', name: 'Photoshop', colors: { ...DEFAULT_THEME_COLORS } },
  ...REBUFFER.map(fromRebuffer),
]

export const DEFAULT_PRESET = 'photoshop'

/** Presets that no longer exist; a settings file naming one gets the default. */
const REMOVED_PRESETS = new Set(['hive'])

const BUILTIN_IDS = new Set(BUILTIN_PRESETS.map((p) => p.id))
const MAX_USER_THEMES = 100
const MAX_NAME = 36

export function isBuiltin(id: string): boolean {
  return BUILTIN_IDS.has(id)
}

/** A settings file's appearance made whole: bad entries dropped, a named
 *  preset's colours taken from the preset. */
export function normalizeThemeState(input: { theme?: unknown; colors?: unknown; userThemes?: unknown }): ThemeState {
  const userThemes = normalizeUserThemes(input.userThemes)
  const named = typeof input.theme === 'string' ? input.theme : ''
  const id = REMOVED_PRESETS.has(named) ? DEFAULT_PRESET : named
  const preset = BUILTIN_PRESETS.find((p) => p.id === id) ?? userThemes.find((p) => p.id === id)
  return {
    theme: preset?.id ?? '',
    colors: preset ? { ...preset.colors } : normalizeThemeColors(input.colors),
    userThemes,
  }
}

function normalizeUserThemes(value: unknown): ThemePreset[] {
  if (!Array.isArray(value)) return []
  const out: ThemePreset[] = []
  const ids = new Set<string>()
  for (const candidate of value) {
    if (typeof candidate !== 'object' || candidate === null) continue
    const c = candidate as Record<string, unknown>
    if (typeof c.id !== 'string' || typeof c.name !== 'string') continue
    const id = c.id.trim().toLowerCase()
    const name = cleanName(c.name)
    if (!validId(id) || BUILTIN_IDS.has(id) || ids.has(id) || !name) continue
    ids.add(id)
    out.push({ id, name, colors: normalizeThemeColors(c.colors) })
    if (out.length >= MAX_USER_THEMES) break
  }
  return out
}

export function allPresets(state: ThemeState): ThemePreset[] {
  return [...BUILTIN_PRESETS, ...state.userThemes]
}

export function selectPreset(state: ThemeState, id: string): ThemeState {
  const preset = allPresets(state).find((p) => p.id === id)
  return preset ? { ...clone(state), theme: preset.id, colors: { ...preset.colors } } : clone(state)
}

export function setColor(state: ThemeState, key: keyof ThemeColors, hex: string): ThemeState {
  if (state.colors[key] === hex) return clone(state)
  return { ...clone(state), theme: '', colors: { ...state.colors, [key]: hex } }
}

export function saveAs(state: ThemeState, name: string): ThemeState {
  const n = cleanName(name)
  if (!n || state.userThemes.length >= MAX_USER_THEMES) return clone(state)
  const id = newId()
  return { ...clone(state), theme: id, userThemes: [...state.userThemes, { id, name: n, colors: { ...state.colors } }] }
}

export function rename(state: ThemeState, id: string, name: string): ThemeState {
  const n = cleanName(name)
  if (!n) return clone(state)
  return { ...clone(state), userThemes: state.userThemes.map((p) => (p.id === id ? { ...p, name: n } : { ...p })) }
}

export function duplicate(state: ThemeState, id: string, name: string): ThemeState {
  const source = state.userThemes.find((p) => p.id === id)
  const n = cleanName(name)
  if (!source || !n || state.userThemes.length >= MAX_USER_THEMES) return clone(state)
  const copy = { id: newId(), name: n, colors: { ...source.colors } }
  return { ...clone(state), theme: copy.id, colors: { ...copy.colors }, userThemes: [...state.userThemes, copy] }
}

export function remove(state: ThemeState, id: string): ThemeState {
  return {
    theme: state.theme === id ? '' : state.theme,
    colors: { ...state.colors },
    userThemes: state.userThemes.filter((p) => p.id !== id).map((p) => ({ ...p, colors: { ...p.colors } })),
  }
}

function clone(s: ThemeState): ThemeState {
  return { theme: s.theme, colors: { ...s.colors }, userThemes: s.userThemes.map((p) => ({ ...p, colors: { ...p.colors } })) }
}

function cleanName(name: string): string | null {
  const n = name.trim().slice(0, MAX_NAME)
  return n.length > 0 ? n : null
}

function validId(id: string): boolean {
  return /^[a-z0-9][a-z0-9._-]{0,63}$/u.test(id)
}

function newId(): string {
  const uuid =
    typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function'
      ? crypto.randomUUID()
      : `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 12)}`
  return `user-${uuid.toLowerCase()}`
}

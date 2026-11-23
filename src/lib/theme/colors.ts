/**
 * The Simple design's colours (D-072). Adapted from hive (github.com/reteren/hive,
 * app/src/theme/colors.ts, same author): five colours the user picks, every
 * other token derived from them, so a theme is always whole and readable.
 *
 * The derived tokens use the names Rebuffer's themes used (--surface-*,
 * --text-*, --accent, …); simple.css points Foundry's tokens at them.
 */

export interface ThemeColors {
  /** Panels, cards, menus. */
  base: string
  /** Selection, the active control, primary buttons. */
  accent: string
  /** Text and icons. */
  text: string
  /** The window behind the panels. */
  board: string
  /** Where the work sits: canvases, lists, fields. */
  work: string
}

export const COLOR_KEYS = ['base', 'accent', 'text', 'board', 'work'] as const satisfies readonly (keyof ThemeColors)[]

/** The Photoshop preset, the default: measured from Photoshop 2025's dark UI. */
export const DEFAULT_THEME_COLORS: Readonly<ThemeColors> = {
  base: '#535353',
  accent: '#1473e6',
  text: '#f0f0f0',
  board: '#282828',
  work: '#282828',
}

export function normalizeHex(value: unknown): string | null {
  return typeof value === 'string' && /^#[\da-f]{6}$/iu.test(value) ? value.toLowerCase() : null
}

export function normalizeThemeColors(value: unknown, fallback: Readonly<ThemeColors> = DEFAULT_THEME_COLORS): ThemeColors {
  const input = asRecord(value)
  return {
    base: normalizeHex(input.base) ?? fallback.base,
    accent: normalizeHex(input.accent) ?? fallback.accent,
    text: normalizeHex(input.text) ?? fallback.text,
    board: normalizeHex(input.board) ?? fallback.board,
    work: normalizeHex(input.work) ?? fallback.work,
  }
}

export function isLight(hex: string): boolean {
  return relativeLuminance(hex) > 0.5
}

/** Every colour token of the Simple design, from the five picked colours. */
export function deriveThemeTokens(c: Readonly<ThemeColors>): Record<string, string> {
  const light = isLight(c.base)
  // One tonal ladder around the panel colour, with Photoshop's proportions:
  // on its #535353 / #282828 / #f0f0f0 these steps land exactly on its
  // #6b6b6b selection, #454545 fields and #383838 lines. Raised things go
  // towards the text; recessed ones towards the window, keeping the theme's
  // hue instead of mixing in black.
  const lift = (amount: number) => mixHex(c.base, c.text, amount)
  const depth = light
    ? mixHex(c.base, c.text, 0.22)
    : contrastRatio(c.base, c.board) >= 1.6
      ? c.board
      : mixHex(c.base, '#000000', 0.52)
  const recess = (amount: number) => mixHex(c.base, depth, amount)
  const text = rgb(c.text)
  const accent = rgb(c.accent)
  return {
    '--bg-0': c.board,
    '--bg-1': c.board,
    '--work': c.work,
    '--surface-1': c.base,
    '--surface-2': lift(0.05),
    '--surface-3': lift(0.08),
    '--surface-4': lift(0.153),
    '--selected': lift(0.153),
    '--inset': light ? c.work : recess(0.33),
    '--thumb': mixHex(c.text, c.base, 0.12),
    '--lamp': mixHex(c.accent, c.base, 0.5),
    '--swatch-empty': lift(0.2),
    '--window-wash': 'none',
    '--overlay-1': `rgba(${text}, ${light ? 0.06 : 0.07})`,
    '--scrim-1': 'rgba(8, 10, 15, 0.55)',
    '--scrim-2': light ? 'rgba(255, 255, 255, 0.78)' : 'rgba(10, 13, 18, 0.6)',
    '--border-1': recess(0.63),
    '--border-2': recess(0.85),
    '--border-3': lift(0.3),
    '--window-border': recess(0.63),
    '--border-media-1': 'rgba(255, 255, 255, 0.14)',
    '--border-media-2': 'rgba(255, 255, 255, 0.18)',
    '--text-1': c.text,
    '--text-2': mixHex(c.text, c.base, 0.32),
    '--text-3': mixHex(c.text, c.base, 0.51),
    '--text-bright': '#ffffff',
    '--accent': c.accent,
    '--accent-rgb': accent,
    '--on-accent': contrastText(c.accent),
    '--ext-1': '#7aa2ff',
    '--ext-2': '#4ec9b0',
    '--ext-3': '#bb9af7',
    '--ext-4': '#e0af68',
    '--ext-5': '#f7768e',
    '--ext-6': '#2ac3de',
    '--ext-7': '#9ece6a',
    '--danger': light ? '#c8323f' : '#f7768e',
    '--ok': light ? '#178a5e' : '#4ec9b0',
    '--warn': light ? '#a66a12' : '#e0af68',
    '--shadow-1': light ? '0 1px 2px rgba(15, 23, 42, 0.12)' : '0 1px 2px rgba(0, 0, 0, 0.35)',
    '--shadow-2': light ? '0 6px 18px rgba(15, 23, 42, 0.14)' : '0 8px 24px rgba(0, 0, 0, 0.45)',
    '--shadow-3': light ? '0 12px 36px rgba(15, 23, 42, 0.18)' : '0 16px 48px rgba(0, 0, 0, 0.55)',
  }
}

export function relativeLuminance(hex: string): number {
  const [r, g, b] = parseHex(hex).map((channel) => {
    const value = channel / 255
    return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4
  }) as [number, number, number]
  return 0.2126 * r + 0.7152 * g + 0.0722 * b
}

/** `foreground` moved `amount` (0..1) of the way to `background`. */
export function mixHex(foreground: string, background: string, amount: number): string {
  const a = parseHex(foreground)
  const b = parseHex(background)
  const w = Math.min(1, Math.max(0, amount))
  return `#${a.map((ch, i) => Math.round(ch + (b[i]! - ch) * w).toString(16).padStart(2, '0')).join('')}`
}

/** `foreground` laid over `background` at `alpha`. */
export function blendColor(foreground: string, background: string, alpha: number): string {
  return mixHex(background, foreground, alpha)
}

/** White whenever it is readable: on a mid blue it looks right even where
 *  black measures a hair higher. */
function contrastText(hex: string): string {
  if (contrastRatio(hex, '#ffffff') >= 4.5) return '#ffffff'
  return contrastRatio(hex, '#000000') >= contrastRatio(hex, '#ffffff') ? '#000000' : '#ffffff'
}

export function contrastRatio(first: string, second: string): number {
  const a = relativeLuminance(first)
  const b = relativeLuminance(second)
  return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05)
}

function rgb(hex: string): string {
  return parseHex(hex).join(', ')
}

function parseHex(hex: string): [number, number, number] {
  const n = normalizeHex(hex) ?? '#000000'
  return [Number.parseInt(n.slice(1, 3), 16), Number.parseInt(n.slice(3, 5), 16), Number.parseInt(n.slice(5, 7), 16)]
}

function asRecord(value: unknown): Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Record<string, unknown>) : {}
}

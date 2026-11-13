/**
 * The app's two skins over one layout (docs/DECISIONS.md D-072): Foundry,
 * the default, and Simple, a flat design coloured by a theme the user picks
 * or edits (src/lib/theme, after hive). The design is `data-design` on
 * <html>; in Simple the theme's derived colour tokens are set inline on
 * <html> as well, and removed again for Foundry. Components that draw
 * Foundry's heavy effects on a canvas (saw sparks, rust) read `look.design`
 * or `isSimple()` and stay idle in Simple.
 */

import { deriveThemeTokens, isLight, normalizeThemeColors, type ThemeColors } from './theme/colors'
import { normalizeThemeState } from './theme/presets'

export type Design = 'foundry' | 'simple'

export const look = $state<{ design: Design }>({ design: 'foundry' })

const CACHE = 'morytools.look'
/** Token names set inline last time, to take them off again. */
let applied: string[] = []

/** Puts the design and, in Simple, the theme's colours on <html>. Remembered
 *  locally too, so the next start paints the right skin before settings
 *  arrive over IPC (no Foundry flash). */
export function applyDesign(appearance: { design: string; theme?: unknown; colors?: unknown; userThemes?: unknown }): void {
  const design: Design = appearance.design === 'simple' ? 'simple' : 'foundry'
  const colors = normalizeThemeState(appearance).colors
  paint(design, colors)
  try {
    localStorage.setItem(CACHE, JSON.stringify({ design, colors }))
  } catch {
    // Storage off: the first frame may show Foundry, nothing worse.
  }
}

/** Live preview while a colour is dragged in the editor: paints, does not cache. */
export function previewColors(colors: ThemeColors): void {
  if (look.design === 'simple') paint('simple', colors)
}

function paint(design: Design, colors: ThemeColors): void {
  look.design = design
  const root = document.documentElement
  root.dataset.design = design
  for (const name of applied) root.style.removeProperty(name)
  applied = []
  if (design === 'simple') {
    for (const [name, value] of Object.entries(deriveThemeTokens(colors))) {
      root.style.setProperty(name, value)
      applied.push(name)
    }
    root.style.colorScheme = isLight(colors.base) ? 'light' : 'dark'
  } else {
    root.style.removeProperty('color-scheme')
  }
}

/** main.ts, before mounting: the skin the app last ran with. */
export function applyCachedDesign(): void {
  let design: Design = 'foundry'
  let colors = normalizeThemeColors(null)
  try {
    const cached = JSON.parse(localStorage.getItem(CACHE) ?? 'null') as { design?: string; colors?: unknown } | null
    if (cached?.design === 'simple') design = 'simple'
    colors = normalizeThemeColors(cached?.colors)
  } catch {
    // A broken cache is ignored; settings correct it a moment later.
  }
  paint(design, colors)
}

/** For code outside components (actions, canvases). */
export function isSimple(): boolean {
  return document.documentElement.dataset.design === 'simple'
}

/** Calls `cb` whenever the design changes. */
export function onDesignChange(cb: () => void): () => void {
  const mo = new MutationObserver(cb)
  mo.observe(document.documentElement, { attributes: true, attributeFilter: ['data-design'] })
  return () => mo.disconnect()
}

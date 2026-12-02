// Keyboard helpers. The default bindings are listed in docs/UX.md; user
// overrides (Settings.hotkeys) plug in here once the hotkey editor exists.

/** True when typing should go to a field, not to an app shortcut. */
export function isEditable(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false
  if (target.isContentEditable) return true
  const tag = target.tagName
  if (tag === 'TEXTAREA' || tag === 'SELECT') return true
  if (tag === 'INPUT') {
    const type = (target as HTMLInputElement).type
    return !['checkbox', 'radio', 'range', 'button', 'submit'].includes(type)
  }
  return false
}

/** On a Mac, Cmd takes Ctrl's place in shortcuts and modified clicks (Ctrl+click is the right button there). */
export const IS_MAC = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent)

/** `KeyboardEvent.key` of the shortcut modifier. */
export const MOD_KEY = IS_MAC ? 'Meta' : 'Control'

/**
 * The shortcut modifier is held: Ctrl, or Cmd on a Mac. For modified clicks
 * and drags; letter shortcuts accept both keys (`actionFor`).
 */
export function modKey(e: { ctrlKey: boolean; metaKey: boolean }): boolean {
  return IS_MAC ? e.metaKey : e.ctrlKey
}

/**
 * Shortcut text as this platform names the keys: on a Mac "Ctrl+S" becomes
 * "Cmd+S" and Alt becomes Option. Ctrl+Tab and Ctrl+PageUp/PageDown stay: Cmd+Tab
 * belongs to macOS.
 */
export function keyLabel(text: string, mac = IS_MAC): string {
  if (!mac) return text
  return text
    .replace(/\bCtrl\b(?!(\+Shift)?\+(Tab|PageDown|PageUp)\b)/g, 'Cmd')
    .replace(/\bAlt\b/g, 'Option')
}

export type Action =
  | 'open'
  | 'paste'
  | 'copy'
  | 'save'
  | 'saveAs'
  | 'saveAll'
  | 'undo'
  | 'redo'
  | 'settings'
  | 'back'
  | 'nextTab'
  | 'prevTab'
  | 'closeTab'

/**
 * The key as printed on a US keyboard, lowercased. Letter shortcuts go by the
 * physical key: with a Russian layout Ctrl+V reports `key` "м", not "v".
 */
export function shortcutKey(e: KeyboardEvent): string {
  if (/^Key[A-Z]$/.test(e.code)) return e.code.slice(3).toLowerCase()
  if (e.code === 'Comma') return ','
  return e.key.toLowerCase()
}

/** Maps a key event to an app action, or null. */
export function actionFor(e: KeyboardEvent): Action | null {
  const ctrl = e.ctrlKey || e.metaKey
  const k = shortcutKey(e)
  if (ctrl && e.altKey && k === 's') return 'saveAll'
  if (ctrl && e.shiftKey && k === 's') return 'saveAs'
  if (ctrl && k === 's') return 'save'
  if (ctrl && k === 'o') return 'open'
  if (ctrl && k === 'v') return 'paste'
  if (ctrl && k === 'c') return 'copy'
  if (ctrl && e.shiftKey && k === 'z') return 'redo'
  if (ctrl && k === 'z') return 'undo'
  if (ctrl && k === 'y') return 'redo'
  if (ctrl && k === ',') return 'settings'
  if (ctrl && e.key === 'Tab') return e.shiftKey ? 'prevTab' : 'nextTab'
  if (ctrl && e.key === 'PageDown') return 'nextTab'
  if (ctrl && e.key === 'PageUp') return 'prevTab'
  if (ctrl && !e.shiftKey && !e.altKey && k === 'w') return 'closeTab'
  if (e.key === 'Escape') return 'back'
  return null
}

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

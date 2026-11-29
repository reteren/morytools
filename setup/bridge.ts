// The page's line to the installer window (crates/mory-setup/src/window.rs):
// messages go out through WebView2's postMessage; replies and events come
// back as calls the window evaluates in the page.

/** What the window knows before Install. */
export interface SetupInfo {
  /** The version this installer puts in. */
  version: string
  /** Where it goes. */
  dir: string
  /** The version already in `dir`, if any. */
  installed: string | null
  /** What is in `dir` is newer: the installer refuses a downgrade. */
  newer: boolean
  /** morytools from `dir` is open (the install closes it). */
  running: boolean
  /** The desktop shortcut switch's starting state. */
  desktop: boolean
  /** The exe carries an installer (a plain cargo build does not). */
  packaged: boolean
  /** The app started this to update itself (D-100): no questions, then open it again. */
  update: boolean
  /** The app's language, when the app started this. */
  lang: string | null
}

/** Progress ticks and the end of the install. */
export interface SetupEvent {
  progress?: number | null
  done?: boolean
  error?: string
}

declare global {
  interface Window {
    ipc: { postMessage(message: string): void }
    __setupReply?: (id: number, value: unknown) => void
    __setupEvent?: (event: SetupEvent) => void
  }
}

let next = 0
const waiting = new Map<number, (value: unknown) => void>()
const listeners = new Set<(event: SetupEvent) => void>()

window.__setupReply = (id, value) => {
  waiting.get(id)?.(value)
  waiting.delete(id)
}
window.__setupEvent = (event) => {
  for (const f of listeners) f(event)
}

/** A command with an answer. */
export function ask<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  const id = ++next
  return new Promise((resolve) => {
    waiting.set(id, resolve as (value: unknown) => void)
    window.ipc.postMessage(JSON.stringify({ ...args, cmd, id }))
  })
}

/** A command without one. */
export function tell(cmd: string, args: Record<string, unknown> = {}): void {
  window.ipc.postMessage(JSON.stringify({ ...args, cmd }))
}

export function onEvent(f: (event: SetupEvent) => void): () => void {
  listeners.add(f)
  return () => listeners.delete(f)
}

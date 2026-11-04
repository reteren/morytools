// App-wide state: where we are, which tools exist, the settings, and the
// file-intake pipe (drop / paste / open / Explorer launch → whoever is on
// screen).

import { open } from '@tauri-apps/plugin-dialog'

import * as ipc from '../ipc'
import { setLanguage } from '../i18n/index.svelte'
import type { FileInfo, Settings, ToolId, ToolInfo } from '../types'

export type Route = { name: 'home' } | { name: 'tool'; tool: ToolId } | { name: 'settings' }

export const app = $state({
  route: { name: 'home' } as Route,
  tools: [] as ToolInfo[],
  settings: null as Settings | null,
  /** Files dropped on the home screen, waiting for a tool to be picked. */
  pending: [] as FileInfo[],
  /** A short message at the bottom of the window. */
  toast: null as string | null,
  /** Where files being dragged over the window are, in CSS pixels; null when none are. */
  dragAt: null as { x: number; y: number } | null,
  /** The screen (`screenKey`) that shows where a drop lands itself: no veil over the whole window there. */
  ownDropVeil: null as string | null,
  /**
   * Tools opened since the app started, in order (D-053). Each stays mounted,
   * hidden while another screen is up, so its files, results, settings, zoom
   * and undo are where they were when you come back; only quitting the app
   * forgets them.
   */
  openTools: [] as ToolId[],
})

/** Which screen a route shows: "home", "settings" or "tool:<id>". */
export function screenKey(route: Route = app.route): string {
  return route.name === 'tool' ? `tool:${route.tool}` : route.name
}

export function navigate(route: Route): void {
  if (route.name === 'tool' && !app.openTools.includes(route.tool)) app.openTools.push(route.tool)
  app.route = route
}

/**
 * For a screen's code, called while it is created (it is on screen then):
 * a check that it still is. Tools stay mounted when hidden (D-053), so their
 * window-wide key handlers ask this first.
 */
export function screenGuard(): () => boolean {
  const key = screenKey()
  return () => screenKey() === key
}

export function toolInfo(id: ToolId): ToolInfo | undefined {
  return app.tools.find((t) => t.id === id)
}

let toastTimer: ReturnType<typeof setTimeout> | undefined
export function toast(message: string): void {
  app.toast = message
  clearTimeout(toastTimer)
  toastTimer = setTimeout(() => (app.toast = null), 3500)
}

// ---- settings -----------------------------------------------------------------

export function applyAppearance(s: Settings): void {
  const root = document.documentElement
  root.classList.toggle('reduced-motion', s.appearance.reducedMotion)
  setLanguage(s.general.language)
}

let saveTimer: ReturnType<typeof setTimeout> | undefined
/** Persist after edits settle; settings pages call this on every change. */
export function saveSettingsSoon(): void {
  const s = app.settings
  if (!s) return
  applyAppearance(s)
  clearTimeout(saveTimer)
  saveTimer = setTimeout(() => {
    ipc.setSettings($state.snapshot(s) as Settings).catch((e) => toast(ipc.asMoryError(e).message))
  }, 300)
}

// ---- file intake ----------------------------------------------------------------
//
// Every screen registers a handler when it is created; incoming file lists go
// to the handler of the screen that is up. Tools stay mounted while hidden
// (D-053), so a handler belongs to the screen it was registered on.

/** `at`: where a drag & drop landed, in CSS pixels of the window. */
type FileHandler = (files: FileInfo[], at?: { x: number; y: number }) => void
const handlers: { screen: string; handler: FileHandler }[] = []

export function onFiles(handler: FileHandler): () => void {
  const entry = { screen: screenKey(), handler }
  handlers.push(entry)
  return () => {
    const i = handlers.lastIndexOf(entry)
    if (i >= 0) handlers.splice(i, 1)
  }
}

/** The handler of a screen, if it is alive. */
function handlerOf(screen: string): FileHandler | undefined {
  for (let i = handlers.length - 1; i >= 0; i--) if (handlers[i]!.screen === screen) return handlers[i]!.handler
  return undefined
}

export async function deliverPaths(paths: string[], at?: { x: number; y: number }): Promise<void> {
  if (paths.length === 0) return
  const files = await ipc.probeFiles(paths)
  if (files.length === 0) return
  const here = handlerOf(screenKey())
  if (here) here(files, at)
  else app.pending = [...app.pending, ...files]
}

/** Ctrl+O and the "Open file" buttons: the system file picker into the intake. */
export async function openFilesDialog(): Promise<void> {
  const picked = await open({ multiple: true })
  if (Array.isArray(picked)) await deliverPaths(picked)
  else if (typeof picked === 'string') await deliverPaths([picked])
}

/** Opens a tool. Files given here are delivered once the tool registered its handler. */
export function openTool(tool: ToolId, files: FileInfo[] = []): void {
  // Already alive (opened earlier, D-053): it does not mount anew and would
  // never take `pending`, so it gets the files straight away, added to what
  // it already holds.
  const alive = handlerOf(screenKey({ name: 'tool', tool }))
  if (alive) {
    navigate({ name: 'tool', tool })
    if (files.length > 0) alive(files)
    return
  }
  app.pending = files
  navigate({ name: 'tool', tool })
}

/** Called by a tool on mount: takes the files that were waiting for it. */
export function takePending(): FileInfo[] {
  const files = app.pending
  app.pending = []
  return files
}

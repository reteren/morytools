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
  /** The tool on screen shows where a drop lands itself: no veil over the whole window. */
  ownDropVeil: false,
})

export function navigate(route: Route): void {
  app.route = route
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
  root.dataset.theme = s.appearance.theme
  if (s.appearance.accent) root.style.setProperty('--accent', s.appearance.accent)
  else root.style.removeProperty('--accent')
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
// The screen on top registers a handler; App routes every incoming file list
// to it. A stack, so a tool page can take over from the home screen and hand
// control back when it unmounts.

/** `at`: where a drag & drop landed, in CSS pixels of the window. */
type FileHandler = (files: FileInfo[], at?: { x: number; y: number }) => void
const handlers: FileHandler[] = []

export function onFiles(handler: FileHandler): () => void {
  handlers.push(handler)
  return () => {
    const i = handlers.lastIndexOf(handler)
    if (i >= 0) handlers.splice(i, 1)
  }
}

export async function deliverPaths(paths: string[], at?: { x: number; y: number }): Promise<void> {
  if (paths.length === 0) return
  const files = await ipc.probeFiles(paths)
  if (files.length === 0) return
  const top = handlers[handlers.length - 1]
  if (top) top(files, at)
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
  // Already open (Explorer's "Open in morytools" again): the tool does not
  // mount anew and would never take `pending`, so hand the files over now.
  const top = handlers[handlers.length - 1]
  if (app.route.name === 'tool' && app.route.tool === tool && top) {
    if (files.length > 0) top(files)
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

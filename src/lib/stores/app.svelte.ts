// App-wide state: where we are, which tools exist, the settings, and the
// file-intake pipe (drop / paste / open / Explorer launch → whoever is on
// screen).

import { open } from '@tauri-apps/plugin-dialog'

import * as ipc from '../ipc'
import { setLanguage, t } from '../i18n/index.svelte'
import { applyDesign } from '../design.svelte'
import type { FileInfo, Settings, ToolId, ToolInfo } from '../types'

export type Route = { name: 'home' } | { name: 'tool'; tool: ToolId } | { name: 'settings' }

export const app = $state({
  route: { name: 'home' } as Route,
  /** The screen before this one: tab to tab switches without the plate drop (App.svelte). */
  from: { name: 'home' } as Route,
  tools: [] as ToolInfo[],
  settings: null as Settings | null,
  /** Files dropped on the home screen, waiting for a tool to be picked. */
  pending: [] as FileInfo[],
  /** A short message at the bottom of the window. */
  toast: null as string | null,
  /** The file a "saved" toast is about: the toast then offers to show it in its folder. */
  toastPath: null as string | null,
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
  /**
   * The same tools in the order their tabs show (D-070): opening order until
   * a tab is dragged. Kept apart from `openTools`, so reordering tabs never
   * moves a mounted tool in the DOM.
   */
  tabOrder: [] as ToolId[],
})

/** Which screen a route shows: "home", "settings" or "tool:<id>". */
export function screenKey(route: Route = app.route): string {
  return route.name === 'tool' ? `tool:${route.tool}` : route.name
}

export function navigate(route: Route): void {
  if (route.name === 'tool' && !app.openTools.includes(route.tool)) {
    app.openTools.push(route.tool)
    app.tabOrder.push(route.tool)
  }
  go(route)
}

function go(route: Route): void {
  app.from = app.route
  app.route = route
}

// ---- tabs (D-070) -----------------------------------------------------------------
//
// Every open tool is a tab in the tool header. Closing a tab unmounts the tool,
// which forgets its files, results and undo; a tool with work that is not
// saved anywhere registers a guard that asks first.

type CloseGuard = () => Promise<boolean>
const closeGuards: { screen: string; guard: CloseGuard }[] = []

/** For a tool's code, called while it is created: asked before its tab closes; false keeps it open. */
export function onCloseTool(guard: CloseGuard): () => void {
  const entry = { screen: screenKey(), guard }
  closeGuards.push(entry)
  return () => {
    const i = closeGuards.indexOf(entry)
    if (i >= 0) closeGuards.splice(i, 1)
  }
}

/** Every open tool's question about unsaved work, in turn (an update closes the app); false when one says stay. */
export async function leaveAllTools(): Promise<boolean> {
  const was = app.route
  for (const { screen, guard } of [...closeGuards]) {
    // The question is about what is on that tab, so it is shown first (as closeTool does).
    if (screenKey() !== screen) navigate({ name: 'tool', tool: screen.slice('tool:'.length) as ToolId })
    if (!(await guard())) return false
  }
  if (app.route !== was) go(was)
  return true
}

/** Drag a tab to another place in the strip (D-070): in front of `before`, or last when null. */
export function moveTab(tool: ToolId, before: ToolId | null): void {
  const from = app.tabOrder.indexOf(tool)
  if (from < 0 || before === tool) return
  const order = app.tabOrder.filter((id) => id !== tool)
  const to = before === null ? order.length : order.indexOf(before)
  if (to < 0) return
  order.splice(to, 0, tool)
  if (order.some((id, i) => id !== app.tabOrder[i])) app.tabOrder = order
}

/** Closes a tool's tab. The tab on screen hands over to its right neighbour, then the left one, then Home. */
export async function closeTool(tool: ToolId): Promise<void> {
  const key = screenKey({ name: 'tool', tool })
  const guard = closeGuards.find((g) => g.screen === key)?.guard
  // Closing a tab in the background leaves you where you were.
  const was = app.route
  if (guard) {
    // A question is about what is on that tab, so it is shown first.
    if (screenKey() !== key) navigate({ name: 'tool', tool })
    if (!(await guard())) return
  }
  const i = app.tabOrder.indexOf(tool)
  if (i < 0) return
  if (screenKey(was) !== key) go(was)
  else if (screenKey() === key) {
    const next = app.tabOrder[i + 1] ?? app.tabOrder[i - 1]
    go(next ? { name: 'tool', tool: next } : { name: 'home' })
  }
  app.tabOrder.splice(i, 1)
  app.openTools.splice(app.openTools.indexOf(tool), 1)
}

/** Ctrl+Tab / Ctrl+Shift+Tab: the next or previous open tool, round the end. From Home or Settings, the first or last one. */
export function cycleTool(step: 1 | -1): void {
  const list = app.tabOrder
  if (list.length === 0) return
  const at = app.route.name === 'tool' ? list.indexOf(app.route.tool) : -1
  const i = at < 0 ? (step > 0 ? 0 : list.length - 1) : (at + step + list.length) % list.length
  navigate({ name: 'tool', tool: list[i]! })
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
export function toast(message: string, path: string | null = null): void {
  app.toast = message
  app.toastPath = path
  clearTimeout(toastTimer)
  // A toast with a button stays longer, so there is time to reach it.
  toastTimer = setTimeout(
    () => {
      app.toast = null
      app.toastPath = null
    },
    path ? 7000 : 3500,
  )
}

/** "Saved to …" with an Open in folder button while it shows. */
export function toastSaved(path: string): void {
  toast(t('result.saved', { path }), path)
}

// ---- settings -----------------------------------------------------------------

export function applyAppearance(s: Settings): void {
  const root = document.documentElement
  root.classList.toggle('reduced-motion', s.appearance.reducedMotion)
  applyDesign(s.appearance)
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

/**
 * How files came: dropped on the window, pasted, picked in the Open dialog, or
 * sent to the tool from elsewhere (Home, Explorer).
 */
export type Intake = 'drop' | 'paste' | 'pick' | 'sent'

/** `at`: where a drag & drop or a paste landed, in CSS pixels of the window. */
type FileHandler = (files: FileInfo[], at: { x: number; y: number } | undefined, how: Intake) => void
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

export async function deliverPaths(paths: string[], how: Intake, at?: { x: number; y: number }): Promise<void> {
  if (paths.length === 0) return
  const files = await ipc.probeFiles(paths)
  if (files.length === 0) return
  const here = handlerOf(screenKey())
  if (here) here(files, at, how)
  else app.pending = [...app.pending, ...files]
}

/** Ctrl+O and the "Open file" buttons: the system file picker into the intake. */
export async function openFilesDialog(): Promise<void> {
  const picked = await open({ multiple: true })
  if (Array.isArray(picked)) await deliverPaths(picked, 'pick')
  else if (typeof picked === 'string') await deliverPaths([picked], 'pick')
}

/** Opens a tool. Files given here are delivered once the tool registered its handler. */
export function openTool(tool: ToolId, files: FileInfo[] = []): void {
  // Already alive (opened earlier, D-053): it does not mount anew and would
  // never take `pending`, so it gets the files straight away, added to what
  // it already holds.
  const alive = handlerOf(screenKey({ name: 'tool', tool }))
  if (alive) {
    navigate({ name: 'tool', tool })
    if (files.length > 0) alive(files, undefined, 'sent')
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

// Updates of the program itself (D-100, docs/UPDATES.md): what the last check
// found, the window that offers it (UpdateWindow.svelte) and the steps after
// "Update and restart". The network, the signature and the installer are all
// in src-tauri/src/updates.rs.

import { getCurrentWindow } from '@tauri-apps/api/window'

import { t } from '../i18n/index.svelte'
import * as ipc from '../ipc'
import type { MoryError, UpdateInfo } from '../types'
import { app, leaveAllTools, saveSettingsSoon } from './app.svelte'
import { confirmState } from './confirm.svelte'
import { networkAllowed } from './packs.svelte'

export const updates = $state<{
  /** The newer version, once a check found one. */
  info: UpdateInfo | null
  open: boolean
  stage: 'offer' | 'downloading' | 'starting'
  progress: number
  cancelling: boolean
  /** Why the last "Update and restart" stopped. */
  error: MoryError | null
  checking: boolean
  /** "Check now" has answered: the newest already, or why not. */
  latest: boolean
  checkError: MoryError | null
}>({
  info: null,
  open: false,
  stage: 'offer',
  progress: 0,
  cancelling: false,
  error: null,
  checking: false,
  latest: false,
  checkError: null,
})

let job = ''
let listening = false

async function check(): Promise<UpdateInfo | null> {
  updates.info = await ipc.updateCheck()
  return updates.info
}

/** Once per start, when the window is there to be seen: a quick action from
    Explorer runs with it hidden and must not go online. */
export async function checkOnStart(): Promise<void> {
  const win = getCurrentWindow()
  if (await win.isVisible()) return quietCheck()
  const off = await win.onFocusChanged(({ payload: focused }) => {
    if (!focused) return
    off()
    void quietCheck()
  })
}

/** Nothing new, no network, no release yet: not a word. */
async function quietCheck(): Promise<void> {
  const s = app.settings
  if (!s?.updates.checkOnStart || !s.privacy.allowNetwork) return
  try {
    const info = await check()
    // Opens by itself only over a Home nothing has been started from, and
    // only for a version not put off yet; else the lamp in the title bar is enough.
    const idle = app.route.name === 'home' && app.openTools.length === 0 && app.pending.length === 0
    if (info?.installed && idle && !confirmState.current && s.updates.dismissed !== info.version) showUpdate()
  } catch {
    // The log has it (updates.rs).
  }
}

/** Settings › Updates › Check now. */
export async function checkNow(): Promise<void> {
  if (updates.checking) return
  if (!(await networkAllowed(t('update.askNetwork'), t('update.allowNetwork')))) return
  updates.checking = true
  updates.latest = false
  updates.checkError = null
  try {
    if (await check()) showUpdate()
    else updates.latest = true
  } catch (e) {
    updates.checkError = ipc.asMoryError(e)
  } finally {
    updates.checking = false
  }
}

export function showUpdate(): void {
  if (!updates.info) return
  if (updates.stage === 'offer') updates.error = null
  updates.open = true
}

/** Later: this version is not offered by itself again, its lamp stays. */
export function laterUpdate(): void {
  if (updates.stage !== 'offer') return
  updates.open = false
  if (app.settings && updates.info?.installed) {
    app.settings.updates.dismissed = updates.info.version
    saveSettingsSoon()
  }
}

/** Unsaved work first, then the download, then the installer; the app closes. */
export async function installUpdate(): Promise<void> {
  if (!updates.info?.installed || updates.stage !== 'offer') return
  updates.error = null
  // The window steps aside while a question is up. A "no" leaves you on that
  // tab to save; the lamp brings the update back.
  if (!(await leaveAllTools())) {
    updates.open = false
    return
  }
  if (!listening) {
    listening = true
    void ipc.onJobProgress((p) => {
      if (p.jobId === job) updates.progress = p.fraction
    })
  }
  job = ipc.newJobId('update')
  updates.progress = 0
  updates.cancelling = false
  updates.stage = 'downloading'
  try {
    await ipc.updateDownload(job)
    updates.stage = 'starting'
    await ipc.updateApply()
  } catch (e) {
    const err = ipc.asMoryError(e)
    if (err.code !== 'cancelled') updates.error = err
    updates.stage = 'offer'
  }
}

export function cancelUpdate(): void {
  if (updates.stage !== 'downloading') return
  updates.cancelling = true
  void ipc.cancelJob(job)
}

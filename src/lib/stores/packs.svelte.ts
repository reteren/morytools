// Pack downloads as one queue for the whole app (3.0.9, author: "a person
// should just open Settings and click to download everything easily").
// Cards anywhere (Settings, a tool asking for its pack) read the same state,
// so a download keeps going when you leave the page, and 'Download all'
// fetches the missing packs one after another.

import { errorText, t } from '../i18n/index.svelte'
import * as ipc from '../ipc'
import type { PackInfo, Settings } from '../types'
import { app, toast } from './app.svelte'
import { confirm } from './confirm.svelte'

interface Active {
  id: string
  jobId: string
  progress: number
  cancelling: boolean
}

export const packs = $state<{
  infos: PackInfo[]
  /** False until the first list arrives (it reads every pack's manifest). */
  loaded: boolean
  queue: string[]
  active: Active | null
  /** Bumped after every install or removal, for cards to tell their tool. */
  changed: number
}>({ infos: [], loaded: false, queue: [], active: null, changed: 0 })

let listening = false

export async function refreshPacks(): Promise<void> {
  if (!listening) {
    listening = true
    void ipc.onJobProgress((p) => {
      if (packs.active && p.jobId === packs.active.jobId) packs.active.progress = p.fraction
    })
  }
  try {
    packs.infos = await ipc.listPacks()
    packs.loaded = true
  } catch (e) {
    toast(errorText(ipc.asMoryError(e)))
  }
}

export function packInfo(id: string): PackInfo | undefined {
  return packs.infos.find((p) => p.id === id)
}

/** With the network off in Settings, downloads ask once; a yes turns it on. */
export async function networkAllowed(question = t('pack.askNetwork'), okLabel = t('pack.allowNetwork')): Promise<boolean> {
  const s = app.settings
  if (!s) return false
  if (s.privacy.allowNetwork) return true
  const yes = await confirm(question, { okLabel })
  if (!yes) return false
  s.privacy.allowNetwork = true
  // The backend checks the saved settings: save before the first download.
  try {
    await ipc.setSettings($state.snapshot(s) as Settings)
  } catch (e) {
    toast(errorText(ipc.asMoryError(e)))
    return false
  }
  return true
}

/** Puts packs in the download queue (skipping installed and queued ones). */
export async function downloadPacks(ids: string[]): Promise<void> {
  const wanted = ids.filter(
    (id) =>
      !packInfo(id)?.installed &&
      !packs.queue.includes(id) &&
      packs.active?.id !== id,
  )
  if (wanted.length === 0 || !(await networkAllowed())) return
  packs.queue.push(...wanted)
  if (!packs.active) void pump()
}

async function pump(): Promise<void> {
  while (packs.queue.length > 0) {
    const id = packs.queue.shift()!
    const name = t(`pack.${id}.name`)
    packs.active = {
      id,
      jobId: ipc.newJobId(`pack-${id}`),
      progress: 0,
      cancelling: false,
    }
    try {
      await ipc.installPack(packs.active.jobId, id)
      toast(t('pack.done', { name }))
    } catch (e) {
      const err = ipc.asMoryError(e)
      if (err.code === 'cancelled') packs.queue = []
      else toast(`${name}: ${errorText(err)}`)
    }
    packs.active = null
    await refreshPacks()
    packs.changed++
  }
}

/** Takes a pack out of the queue, or stops its download (and the rest). */
export function cancelPack(id: string): void {
  if (packs.active?.id === id) {
    packs.active.cancelling = true
    void ipc.cancelJob(packs.active.jobId)
  } else {
    packs.queue = packs.queue.filter((q) => q !== id)
  }
}

export function cancelAllPacks(): void {
  packs.queue = []
  if (packs.active) cancelPack(packs.active.id)
}

/** 'Install from file…' and Remove run outside the queue. */
export async function installPackFromFile(
  id: string,
  path: string,
): Promise<void> {
  const jobId = ipc.newJobId(`pack-${id}`)
  packs.active = { id, jobId, progress: 0, cancelling: false }
  try {
    await ipc.installPackFile(jobId, path)
    toast(t('pack.done', { name: t(`pack.${id}.name`) }))
  } catch (e) {
    const err = ipc.asMoryError(e)
    if (err.code !== 'cancelled') toast(errorText(err))
  } finally {
    packs.active = null
    await refreshPacks()
    packs.changed++
    if (packs.queue.length > 0) void pump()
  }
}

export async function removePack(id: string): Promise<void> {
  try {
    await ipc.removePack(id)
    toast(t('pack.removed', { name: t(`pack.${id}.name`) }))
  } catch (e) {
    toast(errorText(ipc.asMoryError(e)))
  }
  await refreshPacks()
  packs.changed++
}

// ---- bundles ------------------------------------------------------------------
//
// Packs grouped by what they are for, installed with one click (3.1.0,
// author: "make packs more compact so you don't download everything apart,
// OCR as one install and so on"). The packs themselves stay separate
// upstream files with their own checksums; a bundle only queues them.

export type BundleId = 'video' | 'upscale' | 'cutout' | 'office' | 'ebooks' | 'vector' | 'pdf' | 'ocr' | 'download'

const BUNDLE_PACKS: Record<Exclude<BundleId, 'ocr'>, string[]> = {
  video: ['ffmpeg'],
  upscale: ['realesrgan'],
  cutout: ['onnxruntime', 'birefnet', 'sam2'],
  office: ['libreoffice', 'pandoc'],
  ebooks: ['calibre'],
  // Before `pdf`: a converter that needs Ghostscript is turning vector files.
  vector: ['inkscape', 'ghostscript', 'uniconvertor'],
  pdf: ['mupdf', 'ghostscript'],
  // FFmpeg comes with `video`: in both, removing one would take it from the other.
  download: ['yt-dlp', 'deno'],
}

export const BUNDLES: BundleId[] = ['video', 'upscale', 'cutout', 'pdf', 'ocr', 'office', 'ebooks', 'vector', 'download']

export function bundlePacks(id: BundleId): string[] {
  if (id === 'ocr') return packs.infos.filter((p) => p.id.startsWith('ocr-')).map((p) => p.id)
  // A Mac has no build of some packs: Rust does not list those.
  return packs.loaded ? BUNDLE_PACKS[id].filter((p) => packInfo(p)) : BUNDLE_PACKS[id]
}

/** The bundle a pack is installed with. */
export function bundleOf(pack: string): BundleId {
  if (pack.startsWith('ocr-')) return 'ocr'
  return (Object.keys(BUNDLE_PACKS) as Exclude<BundleId, 'ocr'>[]).find((b) => BUNDLE_PACKS[b].includes(pack)) ?? 'video'
}

/** What is left to fetch of `ids`, and how much that downloads. */
export function missingOf(ids: readonly string[]): { ids: string[]; bytes: number } {
  const out = packs.infos.filter((p) => ids.includes(p.id) && !p.installed && p.downloadSize)
  return { ids: out.map((p) => p.id), bytes: out.reduce((n, p) => n + (p.downloadSize ?? 0), 0) }
}

/** Removes a bundle's packs, keeping one another installed bundle still uses. */
export async function removeBundle(id: BundleId): Promise<void> {
  const installed = (p: string) => !!packInfo(p)?.installed
  for (const p of bundlePacks(id).filter(installed)) {
    const shared = BUNDLES.some(
      (b) => b !== id && bundlePacks(b).includes(p) && bundlePacks(b).some((q) => q !== p && installed(q)),
    )
    if (shared) continue
    try {
      await ipc.removePack(p)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }
  toast(t('pack.removed', { name: t(`bundle.${id}.name`) }))
  await refreshPacks()
  packs.changed++
}

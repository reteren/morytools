<!--
  Downloader (docs/tools/downloader.md, D-087, D-089): videos and sound from
  YouTube, TikTok, Instagram and Facebook links through the yt-dlp pack, which
  keeps itself up to date.

    links (left) · link field and preview (center) · quality, engine (right)

  Each link keeps its own choice; the last one is the default for the next.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { open, save } from '@tauri-apps/plugin-dialog'
  import { revealItemInDir } from '@tauri-apps/plugin-opener'

  import JobProgress from '../../lib/components/JobProgress.svelte'
  import MediaPlayer from '../../lib/components/MediaPlayer.svelte'
  import PackGate from '../../lib/components/PackGate.svelte'
  import SawBar from '../../lib/components/SawBar.svelte'
  import { formatBytes, formatDuration } from '../../lib/format'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { actionFor, isEditable } from '../../lib/keys'
  import { app, onFiles, saveSettingsSoon, screenGuard, toast, toastSaved } from '../../lib/stores/app.svelte'
  import { confirm } from '../../lib/stores/confirm.svelte'
  import type { BundleId } from '../../lib/stores/packs.svelte'
  import type {
    DownloadEngine,
    DownloadParams,
    DownloadProgress,
    DownloadQuality,
    LinkInfo,
    MoryError,
    Settings,
    StagedResult,
  } from '../../lib/types'

  type State = 'looking' | 'ready' | 'waiting' | 'busy' | 'done' | 'error'

  interface Item {
    key: number
    url: string
    info: LinkInfo | null
    params: DownloadParams
    state: State
    progress: DownloadProgress | null
    result: StagedResult | null
    savedPath: string | null
    error: MoryError | null
    jobId: string | null
    cancelling: boolean
  }

  const AT_ONCE = 2
  const BITRATES = [128, 192, 256, 320]
  const LINKS = /(?:https?:\/\/)?(?:[\w-]+\.)*(?:youtube\.com|youtu\.be|youtube-nocookie\.com|tiktok\.com|instagram\.com|facebook\.com|fb\.watch)\/[^\s<>"']+/gi

  let items = $state<Item[]>([])
  let selected = $state(0)
  let link = $state('')
  let field: HTMLInputElement | undefined = $state()
  let gate = $state<BundleId[] | null>(null)
  let engine = $state<DownloadEngine | null>(null)
  let checking = $state(false)
  let nextKey = 0
  let dragStart: { x: number; y: number; path: string; pointerId: number; button: HTMLButtonElement } | null = null

  const current = $derived(items[selected])
  const prefs = $derived(app.settings?.downloader)
  const running = $derived(items.filter((i) => i.state === 'busy' || i.state === 'waiting'))
  const choice = $derived<DownloadParams | undefined>(current?.params ?? prefs)
  const locked = $derived(current?.state === 'busy' || current?.state === 'waiting')
  const todo = $derived(items.filter((i) => i.info && (i.state === 'ready' || i.state === 'error')))
  const chosen = $derived(current?.info && choice ? effective(current.info.qualities, choice.height) : null)
  /** What the key will fetch: "1080p60" or "MP3 320 kbps" (3.2.0, author: a remembered Sound only surprised). */
  const whatLabel = $derived.by(() => {
    if (!choice || !current?.info) return ''
    if (choice.mode === 'audio') return choice.audioFormat === 'm4a' ? t('downloader.m4a') : `${t('downloader.mp3')} ${t('downloader.kbps', { n: choice.bitrate })}`
    return chosen ? qualityName(chosen) : ''
  })

  // ---- links --------------------------------------------------------------------

  function linksIn(text: string): string[] {
    return [...new Set(text.match(LINKS) ?? [])]
  }

  function addLinks(links: string[]): void {
    if (!prefs) return
    let added = -1
    for (const url of links) {
      if (items.some((i) => i.url === url)) {
        toast(t('downloader.already'))
        continue
      }
      const { mode, height, audioFormat, bitrate, tags, h264 } = prefs
      items.push({
        key: nextKey++,
        url,
        info: null,
        params: { mode, height, audioFormat, bitrate, tags, h264 },
        state: 'looking',
        progress: null,
        result: null,
        savedPath: null,
        error: null,
        jobId: null,
        cancelling: false,
      })
      added = items.length - 1
      void look(items[added]!)
    }
    if (added >= 0) selected = added
    link = ''
  }

  function submit(): void {
    const links = linksIn(link)
    if (links.length === 0) toast(t('downloader.noLinks'))
    else addLinks(links)
  }

  function onPaste(e: ClipboardEvent): void {
    const links = linksIn(e.clipboardData?.getData('text/plain') ?? '')
    if (links.length === 0) return
    e.preventDefault()
    addLinks(links)
  }

  async function look(item: Item): Promise<void> {
    item.state = 'looking'
    item.error = null
    const jobId = ipc.newJobId('downloader')
    item.jobId = jobId
    try {
      item.info = await ipc.downloaderProbe(jobId, item.url)
      item.state = 'ready'
    } catch (e) {
      item.error = ipc.asMoryError(e)
      item.state = 'error'
    } finally {
      item.jobId = null
      item.cancelling = false
      void refreshEngine()
    }
  }

  function removeItem(i: number): void {
    const item = items[i]
    if (!item || item.state === 'busy') return
    if (item.jobId) void ipc.cancelJob(item.jobId)
    items.splice(i, 1)
    if (selected > i || selected >= items.length) selected = Math.max(0, selected - 1)
  }

  // ---- what to download -----------------------------------------------------------

  /** The size a wish becomes for this video: the largest not above it. */
  function effective(list: DownloadQuality[], height: number | null): DownloadQuality | null {
    if (height === null) return list[0] ?? null
    return list.find((q) => q.height <= height) ?? list[list.length - 1] ?? null
  }

  function qualityName(q: DownloadQuality): string {
    return t('downloader.size', { height: q.height, fps: q.fps > 30 ? q.fps : '' })
  }

  function expectedBytes(info: LinkInfo, p: DownloadParams): number | null {
    if (p.mode === 'video') return effective(info.qualities, p.height)?.bytes ?? null
    if (p.audioFormat === 'm4a') return info.audioBytes
    return info.durationMs === null ? null : Math.round((info.durationMs / 8000) * p.bitrate * 1000)
  }

  function apply(item: Item, patch: Partial<DownloadParams>): void {
    if (item.state === 'busy' || item.state === 'waiting') return
    item.params = { ...item.params, ...patch }
    // The file made with the old choice is not what the panel says any more.
    if (item.result) {
      item.result = null
      item.savedPath = null
    }
    if (item.info) {
      item.state = 'ready'
      item.error = null
    }
  }

  function set(patch: Partial<DownloadParams>): void {
    if (current) apply(current, patch)
    if (prefs) {
      Object.assign(prefs, patch)
      saveSettingsSoon()
    }
  }

  function useForAll(): void {
    if (!current) return
    const params = { ...current.params }
    for (const item of items) if (item !== current) apply(item, params)
  }

  // ---- running --------------------------------------------------------------------

  function enqueue(list: Item[]): void {
    for (const item of list) {
      if (!item.info || item.state === 'busy' || item.state === 'waiting') continue
      item.state = 'waiting'
      item.error = null
      item.result = null
      item.savedPath = null
      item.progress = null
    }
    pump()
  }

  function pump(): void {
    let free = AT_ONCE - items.filter((i) => i.state === 'busy').length
    for (const item of items) {
      if (free <= 0) return
      if (item.state !== 'waiting') continue
      free--
      void fetchItem(item)
    }
  }

  async function fetchItem(item: Item): Promise<void> {
    item.state = 'busy'
    const jobId = ipc.newJobId('downloader')
    item.jobId = jobId
    try {
      item.result = await ipc.downloaderFetch(jobId, item.url, item.info!.title, $state.snapshot(item.params))
      item.state = 'done'
      if (prefs?.saveWhenDone) await saveItem(item, true, true)
    } catch (e) {
      item.error = ipc.asMoryError(e)
      item.state = item.error.code === 'cancelled' ? 'ready' : 'error'
    } finally {
      item.jobId = null
      item.cancelling = false
      item.progress = null
      pump()
      void refreshEngine()
    }
  }

  function cancel(item: Item): void {
    if (item.state === 'waiting') item.state = 'ready'
    else if (item.jobId && !item.cancelling) {
      item.cancelling = true
      ipc.cancelJob(item.jobId).catch((e) => toast(errorText(ipc.asMoryError(e))))
    }
  }

  function cancelAll(): void {
    for (const item of items) if (item.state === 'waiting' || item.state === 'busy') cancel(item)
  }

  // ---- saving ---------------------------------------------------------------------

  async function saveItem(item: Item, quiet = false, unattended = false): Promise<string | null> {
    const result = item.result
    if (!result) return null
    const args = {
      staged: result.path,
      source: null,
      tool: 'downloader' as const,
      width: null,
      height: null,
      overwrite: false,
      unattended,
    }
    try {
      let outcome = await ipc.saveResult(args)
      if (outcome.kind === 'exists') {
        const yes = await confirm(t('result.exists', { path: outcome.path }), { kind: 'warning', okLabel: t('action.overwrite') })
        if (!yes) return null
        outcome = await ipc.saveResult({ ...args, overwrite: true })
      }
      if (item.result === result) item.savedPath = outcome.path
      if (!quiet || running.length === 0) toastSaved(outcome.path)
      return outcome.path
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
      return null
    }
  }

  async function saveAs(item: Item): Promise<void> {
    const result = item.result
    if (!result) return
    const file = result.path.split(/[\\/]/).pop()!.replace(/^\d{4}-/, '')
    const ext = file.split('.').pop() ?? 'mp4'
    const dest = await save({ defaultPath: file, filters: [{ name: ext.toUpperCase(), extensions: [ext] }] })
    if (!dest) return
    try {
      const path = await ipc.saveResultTo(result.path, dest)
      if (item.result === result) item.savedPath = path
      toastSaved(path)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function saveAll(): Promise<void> {
    let last: string | null = null
    for (const item of items) if (item.result && !item.savedPath) last = (await saveItem(item, true)) ?? last
    if (last) {
      toastSaved(last)
      if (app.settings?.output.openFolderAfterSaveAll) void showInFolder(last)
    }
  }

  async function copy(item: Item): Promise<void> {
    if (!item.result) return
    try {
      await ipc.copyImageToClipboard(item.result.path)
      toast(t('result.copied'))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function showInFolder(path: string): Promise<void> {
    try {
      await revealItemInDir(path)
    } catch {
      toast(t('error.revealFile'))
    }
  }

  async function changeFolder(): Promise<void> {
    if (!prefs) return
    const dir = await open({ directory: true, defaultPath: folder || undefined })
    if (typeof dir !== 'string') return
    prefs.folder = dir
    saveSettingsSoon()
  }

  let outputFolder = $state('')
  const folder = $derived(prefs?.folder ?? app.settings?.output.folder ?? outputFolder)

  // ---- dragging the file out --------------------------------------------------------

  function stopDrag(pointerId?: number): void {
    if (!dragStart || (pointerId !== undefined && dragStart.pointerId !== pointerId)) return
    const { button, pointerId: captured } = dragStart
    dragStart = null
    if (button.hasPointerCapture(captured)) button.releasePointerCapture(captured)
  }

  function startDrag(e: PointerEvent, path: string): void {
    if (e.button !== 0 || e.pointerType !== 'mouse') return
    e.preventDefault()
    stopDrag()
    const button = e.currentTarget as HTMLButtonElement
    button.setPointerCapture(e.pointerId)
    dragStart = { x: e.clientX, y: e.clientY, path, pointerId: e.pointerId, button }
  }

  function moveDrag(e: PointerEvent): void {
    if (!dragStart || e.pointerId !== dragStart.pointerId) return
    if (!(e.buttons & 1)) return stopDrag(e.pointerId)
    if (Math.hypot(e.clientX - dragStart.x, e.clientY - dragStart.y) < 5) return
    const path = dragStart.path
    stopDrag(e.pointerId)
    ipc.beginDrag(path).catch((error) => toast(errorText(ipc.asMoryError(error))))
  }

  // ---- yt-dlp -----------------------------------------------------------------------

  async function refreshEngine(): Promise<void> {
    try {
      engine = await ipc.downloaderStatus()
    } catch {
      // Only the version line is missing then.
    }
  }

  async function packsChanged(): Promise<void> {
    try {
      const list = await ipc.listPacks()
      const has = (id: string) => !!list.find((p) => p.id === id)?.installed
      const missing: BundleId[] = []
      if (!has('yt-dlp') || !has('deno')) missing.push('download')
      if (!has('ffmpeg')) missing.push('video')
      gate = missing
      await refreshEngine()
      if (missing.length === 0) await update(false)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function update(force: boolean): Promise<void> {
    if (checking) return
    if (!force && !app.settings?.privacy.allowNetwork) return
    checking = true
    try {
      // The backend reads the saved settings: the nightly switch must be there first.
      if (force && app.settings) await ipc.setSettings($state.snapshot(app.settings) as Settings)
      engine = await ipc.downloaderUpdate(ipc.newJobId('downloader'), force)
      const version = engine.version ?? ''
      if (engine.updated) toast(t('downloader.updated', { version }))
      else if (force) toast(t('downloader.latest', { version }))
    } catch (e) {
      // On its own it stays quiet: the old version may still work.
      if (force) toast(errorText(ipc.asMoryError(e)))
    } finally {
      checking = false
    }
  }

  const checkedAt = $derived(
    engine?.lastCheck
      ? t('downloader.checked', {
          when: new Date(engine.lastCheck * 1000).toLocaleString(undefined, { dateStyle: 'short', timeStyle: 'short' }),
        })
      : t('downloader.never'),
  )

  onMount(() => {
    void packsChanged()
    void ipc.defaultOutputFolder().then((dir) => (outputFolder = dir))
    // No files here; without a handler they would wait on the home screen.
    const offFiles = onFiles((files) => {
      const f = files[0]
      if (f) toast(t('files.unsupported', { name: f.name, ext: f.ext }))
    })
    const progress = ipc.onDownloadProgress((p) => {
      const item = items.find((i) => i.jobId === p.jobId)
      if (item) item.progress = p
    })
    return () => {
      for (const item of items) if (item.jobId) void ipc.cancelJob(item.jobId)
      items = []
      stopDrag()
      offFiles()
      progress.then((un) => un())
    }
  })

  // ---- keys -------------------------------------------------------------------------

  /** Hidden tools stay mounted (D-053): keys belong to the one on screen. */
  const onScreen = screenGuard()

  function onKey(e: KeyboardEvent): void {
    if (!onScreen() || e.defaultPrevented || isEditable(e.target)) return
    const action = actionFor(e)
    if (action === 'paste') {
      // The field takes the paste itself, and App's own Ctrl+V (files) stays out of it.
      if (!field) return
      field.focus()
      e.stopPropagation()
      return
    }
    if (action === 'back' && running.length > 0) {
      cancelAll()
      e.preventDefault()
      e.stopPropagation()
      return
    }
    const item = current
    if (!item) return
    // Enter on a focused button presses that button.
    if (e.key === 'Enter' && !e.ctrlKey && !e.altKey && !(e.target instanceof HTMLButtonElement)) {
      enqueue([item])
    } else if (action === 'save') void saveItem(item)
    else if (action === 'saveAs') void saveAs(item)
    else if (action === 'saveAll') void saveAll()
    else if (action === 'copy' && item.result && !getSelection()?.toString()) void copy(item)
    else return
    e.preventDefault()
  }

  // ---- what the rows say --------------------------------------------------------------

  function percent(item: Item): number {
    return item.progress?.stage === 'download' && item.progress.fraction !== null ? item.progress.fraction : NaN
  }

  function progressText(p: DownloadProgress | null): string {
    if (p?.stage === 'process') return t('downloader.processing')
    const parts: string[] = []
    if (p?.speed) parts.push(t('downloader.speed', { speed: formatBytes(Math.round(p.speed)) }))
    if (p?.eta) parts.push(t('downloader.left', { time: formatDuration(p.eta * 1000) }))
    return parts.join(' · ')
  }

  function statusText(item: Item): string {
    switch (item.state) {
      case 'looking':
        return t('downloader.looking')
      case 'waiting':
        return t('downloader.waiting')
      case 'busy':
        return progressText(item.progress)
      case 'done':
        return `${item.savedPath ? t('downloader.saved') : t('downloader.done')} · ${formatBytes(item.result?.bytes ?? 0)}`
      case 'error':
        return item.error ? errorText(item.error) : ''
      default:
        return [item.info?.uploader, item.info?.durationMs ? formatDuration(item.info.durationMs) : null].filter(Boolean).join(' · ')
    }
  }

  const isAudioFile = (path: string): boolean => /\.(mp3|m4a)$/i.test(path)
</script>

<svelte:window onkeydowncapture={onKey} onpointermove={moveDrag} onpointerup={(e) => stopDrag(e.pointerId)} onpointercancel={(e) => stopDrag(e.pointerId)} />

<div class="tool">
  <!-- links -->
  <aside class="files well beam-r">
    {#each items as item, i (item.key)}
      <div class="file" class:active={i === selected}>
        <button class="pick" onclick={() => (selected = i)} title={item.error?.message ?? item.info?.title ?? item.url}>
          {#if item.info?.cover}
            <img src={ipc.fileUrl(item.info.cover)} alt="" loading="lazy" decoding="async" />
          {:else}
            <span class="blank" aria-hidden="true"></span>
          {/if}
          <span class="meta">
            <span class="fname">{item.info?.title ?? item.url}</span>
            <span class="status small" class:error-text={item.state === 'error'} class:muted={item.state !== 'error'}>{statusText(item)}</span>
          </span>
          {#if item.state === 'busy' || item.state === 'looking'}<SawBar fraction={percent(item)} />{/if}
        </button>
        <button class="btn ghost x" title={t('files.remove')} disabled={item.state === 'busy'} onclick={() => removeItem(i)}>×</button>
      </div>
    {/each}
  </aside>

  <!-- link field and preview -->
  <main class="center">
    {#if gate && gate.length > 0}
      <div class="stage well">
        <PackGate bundles={gate} reason={t('downloader.needsPack')} note={t('downloader.gateNote')} onChange={() => void packsChanged()} />
      </div>
    {:else}
      <form
        class="bar plate"
        onsubmit={(e) => {
          e.preventDefault()
          submit()
        }}
      >
        <input
          class="field grow"
          type="text"
          spellcheck="false"
          autocomplete="off"
          aria-label={t('downloader.link')}
          placeholder={t('downloader.placeholder')}
          bind:this={field}
          bind:value={link}
          onpaste={onPaste}
        />
        <button class="btn primary" type="submit" title={t('downloader.addTip')} disabled={!link.trim()}>{t('downloader.add')}</button>
      </form>
      <div class="stage well">
        {#if !current}
          <p class="empty muted">{t('downloader.empty')}</p>
        {:else}
          <div class="show">
            {#if current.result && !isAudioFile(current.result.path)}
              <MediaPlayer src={ipc.fileUrl(current.result.path)} poster={current.info?.cover ? ipc.fileUrl(current.info.cover) : null} />
            {:else}
              {#if current.info?.cover}
                <img class="cover" src={ipc.fileUrl(current.info.cover)} alt="" />
              {/if}
              {#if current.result}
                <MediaPlayer src={ipc.fileUrl(current.result.path)} video={false} />
              {/if}
            {/if}
          </div>
          <div class="caption">
            <strong class="title">{current.info?.title ?? current.url}</strong>
            {#if current.info}
              <span class="muted small">
                {[current.info.uploader, current.info.durationMs ? formatDuration(current.info.durationMs) : null].filter(Boolean).join(' · ')}
              </span>
            {:else if current.state === 'looking'}
              <span class="muted small">{t('downloader.looking')}</span>
            {/if}
            {#if current.state === 'error' && current.error}
              <span class="error-text small" title={current.error.message}>{errorText(current.error)}</span>
              <span class="muted small detail">{current.error.message}</span>
              <button class="btn" onclick={() => (current.info ? enqueue([current]) : void look(current))}>{t('downloader.retry')}</button>
            {/if}
          </div>
        {/if}
      </div>
    {/if}
  </main>

  <!-- quality, saving, yt-dlp -->
  <aside class="panel plate rusted beam-l">
    {#if choice && prefs && gate?.length === 0}
      <div class="opt">
        <span class="label">{t('downloader.what')}</span>
        <div class="segmented" role="group" aria-label={t('downloader.what')}>
          <button class="btn" aria-pressed={choice.mode === 'video'} disabled={locked} onclick={() => set({ mode: 'video' })}>{t('downloader.video')}</button>
          <button class="btn" aria-pressed={choice.mode === 'audio'} disabled={locked} onclick={() => set({ mode: 'audio' })}>{t('downloader.audio')}</button>
        </div>
      </div>

      {#if choice.mode === 'video'}
        <label>
          <span class="label">{t('downloader.quality')}</span>
          <select
            class="field"
            disabled={locked}
            value={choice.height === null ? 'best' : String(current?.info ? (chosen?.height ?? choice.height) : choice.height)}
            onchange={(e) => set({ height: e.currentTarget.value === 'best' ? null : Number(e.currentTarget.value) })}
          >
            {#if current?.info && current.info.qualities.length > 0}
              <option value="best">{t('downloader.best')} ({qualityName(current.info.qualities[0]!)})</option>
              {#each current.info.qualities as q (q.height)}
                <option value={String(q.height)}>{qualityName(q)}{q.bytes ? ` · ${t('downloader.about', { size: formatBytes(q.bytes) })}` : ''}</option>
              {/each}
            {:else}
              <option value="best">{t('downloader.best')}</option>
              {#each [...new Set([2160, 1440, 1080, 720, 480, 360, ...(choice.height ? [choice.height] : [])])].sort((a, b) => b - a) as h (h)}
                <option value={String(h)}>{t('downloader.upTo', { height: h })}</option>
              {/each}
            {/if}
          </select>
        </label>
        {#if chosen && !chosen.h264}
          <label class="check" title={t('downloader.h264Tip')}>
            <input type="checkbox" checked={choice.h264} disabled={locked} onchange={(e) => set({ h264: e.currentTarget.checked })} />
            {t('downloader.h264')}
          </label>
          <p class="muted small">{choice.h264 ? t('downloader.h264Note') : t('downloader.notH264')}</p>
        {/if}
      {:else}
        <div class="opt">
          <span class="label">{t('downloader.format')}</span>
          <div class="segmented" role="group" aria-label={t('downloader.format')}>
            <button class="btn" aria-pressed={choice.audioFormat === 'mp3'} disabled={locked} onclick={() => set({ audioFormat: 'mp3' })}>{t('downloader.mp3')}</button>
            <button class="btn" aria-pressed={choice.audioFormat === 'm4a'} disabled={locked} title={t('downloader.m4aTip')} onclick={() => set({ audioFormat: 'm4a' })}>{t('downloader.m4a')}</button>
          </div>
        </div>
        {#if choice.audioFormat === 'mp3'}
          <label>
            <span class="label">{t('downloader.bitrate')}</span>
            <select class="field" disabled={locked} value={String(choice.bitrate)} onchange={(e) => set({ bitrate: Number(e.currentTarget.value) })}>
              {#each BITRATES as n (n)}<option value={String(n)}>{t('downloader.kbps', { n })}</option>{/each}
            </select>
          </label>
          {#if choice.bitrate > 192}<p class="muted small">{t('downloader.bitrateNote')}</p>{/if}
        {/if}
        <label class="check">
          <input type="checkbox" checked={choice.tags} disabled={locked} onchange={(e) => set({ tags: e.currentTarget.checked })} />
          {t('downloader.tags')}
        </label>
      {/if}

      {#if current?.info}
        {@const size = expectedBytes(current.info, choice)}
        {#if size && choice.mode === 'audio'}<p class="small">{t('downloader.about', { size: formatBytes(size) })}</p>{/if}
      {/if}

      <button class="btn primary" title={t('downloader.runTip')} disabled={!current?.info || locked} onclick={() => current && enqueue([current])}>
        {current?.state === 'done' ? t('downloader.again') : t('downloader.run')}{whatLabel ? ` · ${whatLabel}` : ''}
      </button>
      {#if items.length > 1}
        <button class="btn" disabled={todo.length === 0} onclick={() => enqueue(todo)}>{t('downloader.runAll')}</button>
        <button class="btn" title={t('downloader.forAllTip')} onclick={useForAll}>{t('downloader.forAll')}</button>
      {/if}

      {#if current && (current.state === 'busy' || current.state === 'waiting')}
        <JobProgress fileName={current.info?.title ?? current.url} fraction={percent(current)} cancelling={current.cancelling} onCancel={() => cancel(current)} />
        {#if current.state === 'busy' && progressText(current.progress)}<p class="muted small">{progressText(current.progress)}</p>{/if}
      {/if}
      {#if running.length > 1}<button class="btn" onclick={cancelAll}>{t('downloader.cancelAll')}</button>{/if}

      {#if current?.result}
        <div class="group">
          <span>{formatBytes(current.result.bytes)}</span>
          <div class="actions">
            <button class="btn primary" onclick={() => saveItem(current)} title="Ctrl+S">{t('action.save')}</button>
            <button class="btn" onclick={() => saveAs(current)} title="Ctrl+Shift+S">{t('action.saveAs')}</button>
            <button class="btn" onclick={() => copy(current)} title="Ctrl+C">{t('action.copy')}</button>
            <button class="btn drag-file" onpointerdown={(e) => startDrag(e, current.result!.path)} onlostpointercapture={(e) => stopDrag(e.pointerId)}>{t('action.dragFile')}</button>
            {#if current.savedPath}
              <button class="btn" onclick={() => showInFolder(current.savedPath!)}>{t('action.showInFolder')}</button>
            {/if}
            {#if items.some((i) => i !== current && i.result && !i.savedPath)}
              <button class="btn" onclick={saveAll} title="Ctrl+Alt+S">{t('action.saveAll')}</button>
            {/if}
          </div>
        </div>
      {/if}

      <div class="group">
        <label class="check">
          <input type="checkbox" bind:checked={prefs.saveWhenDone} onchange={saveSettingsSoon} />
          {t('downloader.saveDone')}
        </label>
        <span class="label">{t('downloader.folder')}</span>
        <div class="inline">
          <input class="field grow" readonly value={folder} title={t('downloader.folderTip', { path: folder })} aria-label={t('downloader.folder')} />
          <button class="btn" onclick={changeFolder}>{t('downloader.change')}</button>
        </div>
      </div>

      <div class="group">
        <span class="label row-label">
          {t('downloader.engine')}
          <span class="led" class:on={!!engine?.version} aria-hidden="true"></span>
        </span>
        <p class="small">
          {t('downloader.version', { version: engine?.version ?? '' })}<br /><span class="muted">{checkedAt}</span>
        </p>
        <label class="check" title={t('downloader.autoUpdateTip')}>
          <input type="checkbox" bind:checked={prefs.autoUpdate} onchange={saveSettingsSoon} />
          {t('downloader.autoUpdate')}
        </label>
        <label class="check" title={t('downloader.nightlyTip')}>
          <input type="checkbox" bind:checked={prefs.nightly} onchange={saveSettingsSoon} />
          {t('downloader.nightly')}
        </label>
        <button class="btn" disabled={checking} onclick={() => update(true)}>{checking ? t('downloader.checking') : t('downloader.check')}</button>
      </div>
    {/if}
  </aside>
</div>

<style>
  .tool {
    display: grid;
    grid-template-columns: 280px 1fr 300px;
    height: 100%;
    min-height: 0;
  }

  .files {
    overflow: auto;
    padding: 6px;
  }

  .file {
    position: relative;
    display: flex;
    align-items: center;
    margin-bottom: 6px;
  }

  .file.active {
    background: var(--well-3);
    box-shadow: inset 3px 0 0 var(--hazard);
    color: var(--text-bright);
  }

  .pick {
    position: relative;
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 1;
    min-width: 0;
    padding: 6px 6px 12px;
    border: 0;
    background: none;
    text-align: start;
    cursor: pointer;
  }

  .pick img,
  .blank {
    flex: none;
    width: 40px;
    height: 40px;
    object-fit: cover;
    background: var(--well-0);
  }

  .meta {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .fname,
  .status {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .fname {
    font-size: var(--fs-sm);
  }

  .x {
    height: 26px;
    padding: 0 8px;
  }

  .center {
    display: grid;
    grid-template-rows: auto minmax(0, 1fr);
    min-width: 0;
    min-height: 0;
  }

  /* The gate takes the whole middle; there is no link field above it. */
  .center > .stage:first-child {
    grid-row: 1 / -1;
  }

  .bar {
    display: flex;
    gap: 8px;
    padding: 10px 12px;
  }

  .grow {
    flex: 1;
    min-width: 0;
  }

  .stage {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-width: 0;
    min-height: 0;
    padding: 20px;
  }

  .empty {
    max-width: 320px;
    margin: auto;
    text-align: center;
  }

  .show {
    display: flex;
    flex: 1;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 14px;
    min-height: 0;
  }

  .cover {
    max-width: 100%;
    min-height: 0;
    max-height: 100%;
    object-fit: contain;
    background: var(--well-0);
    box-shadow: var(--sunken);
  }

  .caption {
    display: flex;
    flex: none;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    max-height: 40%;
    overflow: auto;
    text-align: center;
  }

  .title {
    display: -webkit-box;
    overflow: hidden;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    flex: none;
    color: var(--text-bright);
    overflow-wrap: anywhere;
  }

  .detail {
    max-width: 60ch;
    overflow-wrap: anywhere;
    user-select: text;
  }

  .panel {
    display: flex;
    flex-direction: column;
    gap: 12px;
    overflow: auto;
    /* clear of the rust that creeps in from the plate's edge */
    padding: 24px 20px 20px;
  }

  /* A long panel scrolls; its rows must not shrink to fit instead. */
  .panel > :global(*) {
    flex-shrink: 0;
  }

  .panel label,
  .opt {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .panel label.check {
    flex-direction: row;
    align-items: center;
    gap: 8px;
  }

  .segmented {
    display: flex;
    gap: 4px;
  }

  .segmented .btn {
    flex: 1;
  }

  .row-label {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .small {
    margin: 0;
    font-size: var(--fs-sm);
  }

  .group {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding-top: 12px;
    box-shadow: inset 0 1px 0 var(--steel-1), inset 0 2px 0 var(--steel-4);
  }

  .inline {
    display: flex;
    gap: 6px;
  }

  .actions {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .drag-file {
    cursor: grab;
  }
</style>

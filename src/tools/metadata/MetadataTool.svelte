<!--
  Metadata (docs/tools/metadata.md): see what a file says about itself and
  strip it without re-encoding.

    file list (left) · groups of fields, private ones marked (center) · what to remove (right)

  Images (JPEG, PNG, WebP) are read in process; video and audio through the
  FFmpeg pack. After a strip the center can show the result's metadata, so
  the user sees what is left.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { save } from '@tauri-apps/plugin-dialog'
  import { confirm } from '../../lib/stores/confirm.svelte'
  import { revealItemInDir } from '@tauri-apps/plugin-opener'

  import AddFilesButton from '../../lib/components/AddFilesButton.svelte'
  import BatchBar from '../../lib/components/BatchBar.svelte'
  import EmptyIntake from '../../lib/components/EmptyIntake.svelte'
  import JobProgress from '../../lib/components/JobProgress.svelte'
  import SawBar from '../../lib/components/SawBar.svelte'
  import PackBundle from '../../lib/components/PackBundle.svelte'
  import { Batch, batchPrefs, type Outcome } from '../../lib/batch.svelte'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { actionFor, isEditable, keyLabel } from '../../lib/keys'
  import { formatBytes } from '../../lib/format'
  import { app, onFiles, screenGuard, takePending, toast, toastSaved } from '../../lib/stores/app.svelte'
  import type { FileInfo, MetadataReport, MoryError, StagedResult, StripMode } from '../../lib/types'

  interface Item {
    info: FileInfo
    report: MetadataReport | null
    result: StagedResult | null
    after: MetadataReport | null
    savedPath: string | null
    error: MoryError | null
    busy: boolean
    cancelling: boolean
    jobId: string | null
    progress: number
  }

  // Mirrors `metadata::IMAGE_EXTENSIONS` and `av::compress::{VIDEO,AUDIO}_EXTENSIONS` via the kinds.
  const IMAGE_EXTS = ['jpg', 'jpeg', 'jfif', 'png', 'apng', 'webp']
  const MODES: StripMode[] = ['all', 'gps', 'camera', 'keep-copyright']

  let items = $state<Item[]>([])
  let selected = $state(0)
  let mode = $state<StripMode>('all')
  let showAfter = $state(false)
  let ffmpegMissing = $state(false)
  let batch = $state<Batch | null>(null)
  let dragStart: { x: number; y: number; path: string; pointerId: number; button: HTMLButtonElement } | null = null
  const cancelledJobIds = new Set<string>()

  const current = $derived(items[selected])
  const activeJob = $derived(items.find((item) => item.busy))
  const batchRunning = $derived(batch !== null && !batch.finished)
  const busy = $derived(activeJob !== undefined || batchRunning)
  const shown = $derived(current ? (showAfter && current.after ? current.after : current.report) : null)
  const allowed = $derived(current?.report?.modes ?? MODES)

  // ---- intake -----------------------------------------------------------------

  function opens(info: FileInfo): boolean {
    return IMAGE_EXTS.includes(info.ext) || info.kind === 'video' || info.kind === 'audio'
  }

  function add(files: FileInfo[]): void {
    for (const info of files) {
      if (!opens(info)) {
        toast(t('files.unsupported', { name: info.name, ext: info.ext }))
        continue
      }
      items.push({ info, report: null, result: null, after: null, savedPath: null, error: null, busy: false, cancelling: false, jobId: null, progress: 0 })
      void load(items[items.length - 1]!)
    }
    if (items.length > 0 && selected >= items.length) selected = items.length - 1
  }

  async function load(item: Item): Promise<void> {
    try {
      item.report = await ipc.metadataRead(item.info.path)
      item.error = null
    } catch (e) {
      const error = ipc.asMoryError(e)
      if (error.code === 'packMissing') ffmpegMissing = true
      item.error = error
    }
  }

  function reloadAll(): void {
    ffmpegMissing = false
    for (const item of items) if (!item.report) void load(item)
  }

  onMount(() => {
    add(takePending())
    const offFiles = onFiles(add)
    const progress = ipc.onJobProgress((p) => {
      const item = items.find((i) => i.jobId === p.jobId)
      if (item) item.progress = p.fraction
    })
    return () => {
      stopAll()
      stopDrag()
      offFiles()
      progress.then((un) => un())
    }
  })

  function setMode(value: StripMode): void {
    mode = value
    for (const item of items) {
      if (item.busy) continue
      item.result = null
      item.after = null
      item.savedPath = null
    }
    showAfter = false
  }

  function privateCount(r: MetadataReport): number {
    return r.groups.filter((g) => g.id !== 'file').reduce((n, g) => n + g.fields.filter((f) => f.private).length, 0)
  }

  function fieldCount(r: MetadataReport): number {
    return r.groups.filter((g) => g.id !== 'file').reduce((n, g) => n + g.fields.length, 0)
  }

  async function copyMapLink(r: MetadataReport): Promise<void> {
    if (!r.position) return
    const { lat, lon } = r.position
    const url = `https://www.openstreetmap.org/?mlat=${lat.toFixed(6)}&mlon=${lon.toFixed(6)}#map=16/${lat.toFixed(6)}/${lon.toFixed(6)}`
    try {
      await navigator.clipboard.writeText(url)
      toast(t('metadata.mapCopied'))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function exportJson(item: Item): Promise<void> {
    const stem = item.info.name.replace(/\.[^.]+$/, '')
    const dest = await save({ defaultPath: `${stem}_metadata.json`, filters: [{ name: 'JSON', extensions: ['json'] }] })
    if (!dest) return
    try {
      await ipc.metadataExport(item.info.path, dest)
      toastSaved(dest)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  // ---- running ----------------------------------------------------------------

  /** Video and audio take only "everything". */
  function modeFor(item: Item): StripMode {
    return item.report?.modes.includes(mode) ? mode : 'all'
  }

  async function run(item: Item): Promise<void> {
    if (busy || !item.report) return
    await work(item)
  }

  /** One file, whatever else runs: the batch queue runs several at once. */
  async function work(item: Item): Promise<void> {
    item.busy = true
    item.cancelling = false
    item.error = null
    item.savedPath = null
    item.progress = 0
    const jobId = ipc.newJobId('metadata')
    item.jobId = jobId
    try {
      const result = await ipc.metadataStrip(jobId, item.info.path, { mode: modeFor(item) })
      if (cancelledJobIds.has(jobId)) {
        item.error = { code: 'cancelled', message: 'cancelled' }
      } else {
        item.result = result
        item.after = await ipc.metadataRead(result.path)
        if (item === current) showAfter = true
      }
    } catch (e) {
      item.error = cancelledJobIds.has(jobId) ? { code: 'cancelled', message: 'cancelled' } : ipc.asMoryError(e)
    } finally {
      cancelledJobIds.delete(jobId)
      item.busy = false
      item.cancelling = false
      item.jobId = null
    }
  }

  /** How a finished work() went, for the batch report. */
  function outcomeOf(item: Item): Outcome {
    if (item.result) return { kind: 'done', bytesIn: item.info.bytes, bytesOut: item.result.bytes }
    const error = item.error
    if (!error || error.code === 'cancelled') return { kind: 'cancelled' }
    if (error.code === 'noGain') return { kind: 'skipped', reason: error }
    return { kind: 'failed', error }
  }

  /** Every file not done yet through the batch queue (Phase 12). */
  async function runAll(): Promise<void> {
    if (busy) return
    const queue = new Batch('metadata', cancelJobs)
    batch = queue
    await queue.run(
      items
        .filter((item) => !item.result)
        .map((item) => ({
          name: item.info.name,
          path: item.info.path,
          run: async (): Promise<Outcome> => {
            if (!item.report) await load(item)
            if (!item.report) return { kind: 'failed', error: item.error ?? { code: 'other', message: item.info.name } }
            await work(item)
            const outcome = outcomeOf(item)
            if (outcome.kind === 'done' && batchPrefs.saveAsDone) await saveItem(item, true, true)
            return outcome
          },
        })),
    )
  }

  function stopAll(): void {
    if (batch && !batch.finished) batch.cancel()
    else cancelJobs()
  }

  function cancelJobs(): void {
    for (const item of items) {
      if (!item.busy || !item.jobId || item.cancelling) continue
      item.cancelling = true
      cancelledJobIds.add(item.jobId)
      ipc.cancelJob(item.jobId).catch((error) => toast(errorText(ipc.asMoryError(error))))
    }
  }

  // ---- saving (same flow as the other tools) -------------------------------------

  function isCurrentResult(item: Item, result: StagedResult): boolean {
    return items.includes(item) && !item.busy && item.result === result
  }

  async function saveItem(item: Item, quiet = false, unattended = false): Promise<string | null> {
    if (!item.result || item.busy) return null
    const result = item.result
    const args = { staged: result.path, source: item.info.path, tool: 'metadata' as const, width: result.width, height: result.height, overwrite: false, unattended }
    try {
      let outcome = await ipc.saveResult(args)
      if (!isCurrentResult(item, result)) return null
      if (outcome.kind === 'exists') {
        const yes = await confirm(t('result.exists', { path: outcome.path }), { kind: 'warning', okLabel: t('action.overwrite') })
        if (!yes || !isCurrentResult(item, result)) return null
        outcome = await ipc.saveResult({ ...args, overwrite: true })
      }
      if (!isCurrentResult(item, result)) return null
      item.savedPath = outcome.path
      if (!quiet) toastSaved(outcome.path)
      return outcome.path
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
      return null
    }
  }

  async function saveAs(item: Item): Promise<void> {
    if (!item.result || item.busy) return
    const result = item.result
    const ext = item.info.ext
    const dest = await save({ defaultPath: item.info.name, filters: [{ name: ext.toUpperCase(), extensions: [ext] }] })
    if (!dest || !isCurrentResult(item, result)) return
    try {
      const path = await ipc.saveResultTo(result.path, dest)
      if (!isCurrentResult(item, result)) return
      item.savedPath = path
      toastSaved(path)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function saveAll(): Promise<void> {
    if (busy) return
    let last: string | null = null
    for (const item of items) last = (await saveItem(item, true)) ?? last
    if (last) {
      toastSaved(last)
      if (app.settings?.output.openFolderAfterSaveAll) void showInFolder(last)
    }
  }

  async function showInFolder(path: string): Promise<void> {
    try {
      await revealItemInDir(path)
    } catch {
      toast(t('error.revealFile'))
    }
  }

  async function copy(item: Item): Promise<void> {
    if (!item.result || item.busy) return
    try {
      await ipc.copyImageToClipboard(item.result.path)
      toast(t('result.copied'))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  function stopDrag(pointerId?: number): void {
    if (!dragStart || (pointerId !== undefined && dragStart.pointerId !== pointerId)) return
    const { button, pointerId: capturedId } = dragStart
    dragStart = null
    if (button.hasPointerCapture(capturedId)) button.releasePointerCapture(capturedId)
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
    if (!(e.buttons & 1)) {
      stopDrag(e.pointerId)
      return
    }
    if (Math.hypot(e.clientX - dragStart.x, e.clientY - dragStart.y) < 5) return
    const path = dragStart.path
    stopDrag(e.pointerId)
    ipc.beginDrag(path).catch((error) => toast(errorText(ipc.asMoryError(error))))
  }

  /** Hidden tools stay mounted (D-053): keys belong to the one on screen. */
  const onScreen = screenGuard()

  function onKey(e: KeyboardEvent): void {
    if (!onScreen()) return
    if (e.defaultPrevented || isEditable(e.target)) return
    const action = actionFor(e)
    if (action === 'back' && busy) {
      stopAll()
      e.preventDefault()
      e.stopPropagation()
      return
    }
    const item = current
    if (item && e.key === 'Enter' && !e.ctrlKey && !e.altKey) {
      void run(item)
      e.preventDefault()
      return
    }
    switch (action) {
      case 'save':
        if (item) void saveItem(item)
        break
      case 'saveAs':
        if (item) void saveAs(item)
        break
      case 'saveAll':
        void saveAll()
        break
      case 'copy':
        if (item) void copy(item)
        break
      default:
        return
    }
    e.preventDefault()
  }

  function select(i: number): void {
    selected = i
    showAfter = !!items[i]?.after
  }

  function removeItem(i: number): void {
    if (busy) return
    items.splice(i, 1)
    if (selected >= items.length) selected = Math.max(0, items.length - 1)
  }
</script>

<svelte:window onkeydowncapture={onKey} onpointermove={moveDrag} onpointerup={(e) => stopDrag(e.pointerId)} onpointercancel={(e) => stopDrag(e.pointerId)} />

<div class="tool">
  <!-- file list -->
  <aside class="files well beam-r">
    {#each items as item, i (item.info.path + i)}
      <div class="file" class:active={i === selected}>
        <button class="pick" onclick={() => select(i)}>
          {#if item.info.kind === 'image'}
            <img src={ipc.fileUrl(item.info.path)} alt="" loading="lazy" decoding="async" />
          {:else}
            <span class="thumb">{item.info.ext.toUpperCase()}</span>
          {/if}
          <span class="meta">
            <span class="fname">{item.info.name}</span>
            <span class="status small">
              {#if item.error}
                <span class="error-text">{errorText(item.error)}</span>
              {:else if item.after}
                <span class="muted">{t('metadata.fields', { n: fieldCount(item.report!) })} → {fieldCount(item.after)}</span>
              {:else if item.report}
                <span class="muted">{t('metadata.fields', { n: fieldCount(item.report) })}</span>
                {#if privateCount(item.report) > 0}<span class="private-text"> · {t('metadata.privateCount', { n: privateCount(item.report) })}</span>{/if}
              {/if}
            </span>
          </span>
          {#if item.busy}<SawBar fraction={item.progress} />{/if}
        </button>
        <button class="btn ghost x" title={t('files.remove')} disabled={busy} onclick={() => removeItem(i)}>×</button>
      </div>
    {/each}
    {#if items.length > 0}<AddFilesButton />{/if}
  </aside>

  <!-- fields -->
  <main class="view well">
    {#if !current}
      <div class="empty"><EmptyIntake /></div>
    {:else if shown}
      {#if current.after}
        <div class="switch" role="group">
          <button class="btn" aria-pressed={!showAfter} onclick={() => (showAfter = false)}>{t('metadata.view.before')}</button>
          <button class="btn" aria-pressed={showAfter} onclick={() => (showAfter = true)}>{t('metadata.view.after')}</button>
        </div>
      {/if}
      {#if fieldCount(shown) === 0}
        <p class="small muted">{t('metadata.clean')}</p>
      {/if}
      {#each shown.groups as group (group.id)}
        <details open class="group">
          <summary>
            {t(`metadata.group.${group.id}`)}
            <span class="muted small">{group.fields.length}</span>
            {#if group.id === 'gps' || (group.id === 'tags' && group.fields.some((f) => f.private))}
              {#if shown.position}
                <button class="btn ghost map" onclick={(e) => { e.preventDefault(); void copyMapLink(shown!) }}>{t('metadata.copyMap')}</button>
              {/if}
            {/if}
          </summary>
          <dl>
            {#each group.fields as f, i (f.name + i)}
              <div class="row" class:private={f.private}>
                <dt>{f.name}{#if f.private} <span class="badge">{t('metadata.private')}</span>{/if}</dt>
                <dd class:long={f.value.length > 160}>{f.value}</dd>
              </div>
            {/each}
          </dl>
        </details>
      {/each}
    {/if}
  </main>

  <!-- what to remove -->
  <aside class="panel plate rusted beam-l">
    {#if ffmpegMissing}
      <p class="small">{t('metadata.needsPack')}</p>
      <PackBundle id="video" onChange={reloadAll} />
    {/if}
    {#if current}
      <fieldset class="modes">
        <legend class="label">{t('metadata.mode')}</legend>
        {#each MODES as m (m)}
          <label class="check">
            <input type="radio" name="strip-mode" value={m} checked={mode === m} disabled={busy || !allowed.includes(m)} onchange={() => setMode(m)} />
            {t(`metadata.mode.${m}`)}
          </label>
        {/each}
      </fieldset>
      {#if !allowed.includes('gps')}
        <p class="small muted">{t('metadata.avOnlyAll')}</p>
      {:else if mode === 'all'}
        <p class="small muted">{t('metadata.modeTip.all')}</p>
      {/if}
      <p class="small muted">{t('metadata.noReencode')}</p>

      <button class="btn primary" title={t('metadata.stripTip')} disabled={busy || !current.report} onclick={() => run(current)}>{t('metadata.strip')}</button>
      {#if items.length > 1}
        <button class="btn" disabled={busy} onclick={runAll}>{t('metadata.stripAll')}</button>
      {/if}
      <button class="btn" disabled={!current.report} onclick={() => exportJson(current)}>{t('metadata.exportJson')}</button>

      {#if items.length > 1 || batch}
        <BatchBar {batch} onClose={() => (batch = null)} />
      {/if}
      {#if activeJob && !batchRunning}
        <JobProgress fileName={activeJob.info.name} fraction={activeJob.progress} cancelling={activeJob.cancelling} onCancel={cancelJobs} />
      {/if}

      {#if current.result}
        <div class="result">
          <span>{t('metadata.result', { size: formatBytes(current.result.bytes), saved: formatBytes(Math.max(0, current.info.bytes - current.result.bytes)) })}</span>
          <div class="actions">
            <button class="btn primary" disabled={current.busy} onclick={() => saveItem(current)} title={keyLabel('Ctrl+S')}>{t('action.save')}</button>
            <button class="btn" disabled={current.busy} onclick={() => saveAs(current)}>{t('action.saveAs')}</button>
            <button class="btn" disabled={current.busy} onclick={() => copy(current)} title={keyLabel('Ctrl+C')}>{t('action.copy')}</button>
            <button class="btn drag-file" disabled={current.busy} onpointerdown={(e) => startDrag(e, current.result!.path)} onlostpointercapture={(e) => stopDrag(e.pointerId)}>{t('action.dragFile')}</button>
            {#if current.savedPath}
              <button class="btn" onclick={() => showInFolder(current.savedPath!)}>{t('action.showInFolder')}</button>
            {/if}
            {#if items.length > 1}
              <button class="btn" disabled={busy} onclick={saveAll} title={keyLabel('Ctrl+Alt+S')}>{t('action.saveAll')}</button>
            {/if}
          </div>
        </div>
      {/if}
    {/if}
  </aside>
</div>

<style>
  .tool {
    display: grid;
    grid-template-columns: 240px 1fr 300px;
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
    margin-bottom: 2px;
  }

  /* The playing track of a 2000s playlist: brighter row, lit marker. */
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
  .thumb {
    flex: none;
    width: 40px;
    height: 40px;
    object-fit: cover;
    background: var(--well-0);
    box-shadow: var(--sunken);
  }

  .thumb {
    display: grid;
    place-items: center;
    font-size: var(--fs-2xs);
    color: var(--text-2);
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

  .private-text {
    color: var(--warn);
  }


  .x {
    height: 26px;
    padding: 0 8px;
  }

  .view {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
    min-height: 0;
    overflow: auto;
    padding: 16px 20px;
  }

  .empty {
    margin: auto;
    max-width: 280px;
    text-align: center;
  }

  .switch {
    display: flex;
    gap: 2px;
  }

  /* The chosen key stays down with a lit strip along its bottom. */
  .btn[aria-pressed='true'] {
    box-shadow: var(--pressed), inset 0 -3px 0 var(--hazard);
  }

  /* A display inside the display: a darker sunken block per group. */
  .group {
    flex: none;
    background: var(--well-0);
    box-shadow: var(--sunken);
  }

  .group[open] summary {
    box-shadow: inset 0 -1px 0 var(--well-2);
  }

  summary {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 12px;
    font-weight: 600;
    cursor: pointer;
  }

  .map {
    margin-inline-start: auto;
    height: 24px;
    font-weight: normal;
  }

  dl {
    margin: 0;
    padding: 0 12px 8px;
  }

  .row {
    display: grid;
    grid-template-columns: minmax(140px, 30%) 1fr;
    gap: 12px;
    padding: 3px 0;
    border-top: 1px dotted var(--well-2);
    font-size: var(--fs-sm);
  }

  .row.private dt,
  .row.private dd {
    color: var(--warn);
  }

  dt {
    color: var(--text-2);
    overflow-wrap: anywhere;
  }

  dd {
    margin: 0;
    overflow-wrap: anywhere;
    white-space: pre-wrap;
    user-select: text;
  }

  /* AI workflows are whole JSON documents. */
  dd.long {
    max-height: 160px;
    overflow: auto;
    font-family: var(--font-mono);
    font-size: var(--fs-xs);
  }

  .badge {
    margin-inline-start: 6px;
    font-size: var(--fs-2xs);
    letter-spacing: var(--track-stamp);
    text-transform: uppercase;
  }

  .panel {
    display: flex;
    flex-direction: column;
    gap: 12px;
    overflow: auto;
    /* clear of the rust that creeps in from the plate\'s edge */
    padding: 24px 20px 20px;
  }

  .panel > :global(*) {
    flex-shrink: 0;
  }

  .modes {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  label.check {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .small {
    margin: 0;
    font-size: var(--fs-sm);
  }

  .result {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding-top: 12px;
    /* an engraved groove across the plate */
    box-shadow: inset 0 1px 0 var(--steel-1), inset 0 2px 0 var(--steel-4);
  }

  .actions {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .drag-file { cursor: grab; }
</style>

<!--
  Resize — the Phase 1 vertical slice (docs/tools/resize.md). Also the
  reference for how every tool page is put together:

    file list (left) · preview / compare (center) · parameters + actions (right)

  Intake (drop, Ctrl+V, Ctrl+O, Explorer) arrives through `onFiles`; results
  live in staging until Save / Save as / Save all / Copy.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { ask, save } from '@tauri-apps/plugin-dialog'
  import { revealItemInDir } from '@tauri-apps/plugin-opener'

  import CompareSlider from '../../lib/components/CompareSlider.svelte'
  import JobProgress from '../../lib/components/JobProgress.svelte'
  import { History } from '../../lib/history'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { actionFor, isEditable } from '../../lib/keys'
  import { formatBytes, formatDelta } from '../../lib/format'
  import { app, onFiles, takePending, toast } from '../../lib/stores/app.svelte'
  import type { FileInfo, MoryError, ResizeFilter, StagedResult } from '../../lib/types'

  interface Item {
    info: FileInfo
    width: number
    height: number
    percent: number | null
    result: StagedResult | null
    savedPath: string | null
    error: MoryError | null
    busy: boolean
    cancelling: boolean
    jobId: string | null
    progress: number
  }

  let items = $state<Item[]>([])
  let selected = $state(0)
  let keepAspect = $state(true)
  let filter = $state<ResizeFilter>('lanczos')
  let dragStart: { x: number; y: number; path: string; pointerId: number; button: HTMLButtonElement } | null = null
  let batchCancelled = false
  const cancelledJobIds = new Set<string>()
  const history = new History()

  const current = $derived(items[selected])
  const activeJob = $derived(items.find((item) => item.busy))
  const anyBusy = $derived(activeJob !== undefined)
  const FILTERS: ResizeFilter[] = ['lanczos', 'bicubic', 'bilinear', 'nearest']

  function add(files: FileInfo[]): void {
    for (const f of files) {
      if ((f.kind !== 'image' && f.kind !== 'animated') || f.width === null || f.height === null) {
        toast(t('files.unsupported', { name: f.name, ext: f.ext }))
        continue
      }
      items.push({
        info: f,
        width: f.width,
        height: f.height,
        percent: 100,
        result: null,
        savedPath: null,
        error: null,
        busy: false,
        cancelling: false,
        jobId: null,
        progress: 0,
      })
    }
    if (items.length > 0 && selected >= items.length) selected = items.length - 1
  }

  onMount(() => {
    add(takePending())
    const offFiles = onFiles(add)
    const progress = ipc.onJobProgress((p) => {
      const item = items.find((i) => i.jobId === p.jobId)
      if (item) item.progress = p.fraction
    })
    return () => {
      cancelJobs()
      stopDrag()
      offFiles()
      progress.then((un) => un())
    }
  })

  // ---- parameters -------------------------------------------------------------

  interface DimensionChange {
    item: Item
    width: number
    height: number
    percent: number | null
  }

  function setDimensions(changes: DimensionChange[]): void {
    const changed = changes.filter(({ item, width, height, percent }) =>
      item.width !== width || item.height !== height || item.percent !== percent,
    )
    if (changed.length === 0) return
    const previous = changed.map(({ item }) => ({
      item,
      width: item.width,
      height: item.height,
      percent: item.percent,
      result: item.result,
      savedPath: item.savedPath,
      error: item.error,
    }))
    history.execute({
      do: () => {
        for (const { item, width, height, percent } of changed) {
          item.width = width
          item.height = height
          item.percent = percent
          item.result = null
          item.savedPath = null
          item.error = null
        }
      },
      undo: () => {
        for (const { item, width, height, percent, result, savedPath, error } of previous) {
          item.width = width
          item.height = height
          item.percent = percent
          item.result = result
          item.savedPath = savedPath
          item.error = error
        }
      },
    })
  }

  function scaledPercent(value: number, original: number): number {
    return Math.max(0.01, Number(((value / original) * 100).toFixed(2)))
  }

  /** Same rule as `resize::proportional` in Rust: round, never 0. */
  function setWidth(item: Item, w: number): void {
    if (!Number.isFinite(w)) return
    const { width: ow, height: oh } = item.info
    if (!ow || !oh) return
    const width = Math.max(1, Math.min(ow, Math.round(w)))
    const height = keepAspect ? Math.max(1, Math.round((width * oh) / ow)) : item.height
    setDimensions([{ item, width, height, percent: keepAspect ? scaledPercent(width, ow) : null }])
  }

  function setHeight(item: Item, h: number): void {
    if (!Number.isFinite(h)) return
    const { width: ow, height: oh } = item.info
    if (!ow || !oh) return
    const height = Math.max(1, Math.min(oh, Math.round(h)))
    const width = keepAspect ? Math.max(1, Math.round((height * ow) / oh)) : item.width
    setDimensions([{ item, width, height, percent: keepAspect ? scaledPercent(height, oh) : null }])
  }

  function percentFor(item: Item): number | '' {
    return item.percent ?? ''
  }

  function setPercent(item: Item, percent: number): void {
    if (!Number.isFinite(percent) || percent <= 0) return
    const { width: ow, height: oh } = item.info
    if (!ow || !oh) return
    const bounded = Math.max(0.01, Math.min(100, percent))
    const scale = bounded / 100
    setDimensions([{
      item,
      width: Math.max(1, Math.min(ow, Math.round(ow * scale))),
      height: Math.max(1, Math.min(oh, Math.round(oh * scale))),
      percent: bounded,
    }])
  }

  function setKeepAspect(next: boolean): void {
    if (next === keepAspect) return
    const previous = keepAspect
    history.execute({ do: () => (keepAspect = next), undo: () => (keepAspect = previous) })
  }

  function setFilter(next: ResizeFilter): void {
    if (next === filter) return
    const previous = filter
    const oldResults = items.map((item) => ({ item, result: item.result, savedPath: item.savedPath, error: item.error }))
    history.execute({
      do: () => {
        filter = next
        for (const item of items) {
          item.result = null
          item.savedPath = null
          item.error = null
        }
      },
      undo: () => {
        filter = previous
        for (const item of items) {
          const old = oldResults.find((entry) => entry.item === item)
          item.result = old?.result ?? null
          item.savedPath = old?.savedPath ?? null
          item.error = old?.error ?? null
        }
      },
    })
  }

  // ---- running ----------------------------------------------------------------

  async function run(item: Item): Promise<void> {
    if (anyBusy) return
    item.busy = true
    item.cancelling = false
    item.error = null
    item.savedPath = null
    item.progress = 0
    const jobId = ipc.newJobId('resize')
    item.jobId = jobId
    try {
      const result = await ipc.resizeImage(jobId, item.info.path, {
        width: item.width,
        height: item.height,
        filter,
      })
      if (cancelledJobIds.has(jobId)) {
        item.result = null
        item.error = { code: 'cancelled', message: 'cancelled' }
      } else {
        item.result = result
      }
    } catch (e) {
      item.error = cancelledJobIds.has(jobId) ? { code: 'cancelled', message: 'cancelled' } : ipc.asMoryError(e)
      item.result = null
    } finally {
      cancelledJobIds.delete(jobId)
      item.busy = false
      item.cancelling = false
      item.jobId = null
    }
  }

  function cancelJobs(): void {
    batchCancelled = true
    for (const item of items) {
      if (!item.busy || !item.jobId || item.cancelling) continue
      item.cancelling = true
      cancelledJobIds.add(item.jobId)
      ipc.cancelJob(item.jobId).catch((error) => {
        toast(errorText(ipc.asMoryError(error)))
      })
    }
  }

  /** 1/2 and 1/4: the one batch action of this tool (answer 7). */
  async function fraction(divisor: number): Promise<void> {
    if (anyBusy) return
    setDimensions(items.map((item) => ({
      item,
      width: Math.max(1, Math.floor((item.info.width ?? 1) / divisor)),
      height: Math.max(1, Math.floor((item.info.height ?? 1) / divisor)),
      percent: 100 / divisor,
    })))
    batchCancelled = false
    for (const item of [...items]) {
      if (batchCancelled) break
      await run(item)
    }
  }

  // ---- saving -----------------------------------------------------------------

  function isCurrentResult(item: Item, result: StagedResult): boolean {
    return items.includes(item) && !item.busy && item.result === result
  }

  async function saveItem(item: Item, quiet = false): Promise<string | null> {
    if (!item.result || item.busy) return null
    const result = item.result
    const args = {
      staged: result.path,
      source: item.info.path,
      tool: 'resize' as const,
      width: result.width,
      height: result.height,
      overwrite: false,
    }
    try {
      let outcome = await ipc.saveResult(args)
      if (!isCurrentResult(item, result)) return null
      if (outcome.kind === 'exists') {
        const yes = await ask(t('result.exists', { path: outcome.path }), { kind: 'warning', okLabel: t('action.overwrite') })
        if (!yes || !isCurrentResult(item, result)) return null
        outcome = await ipc.saveResult({ ...args, overwrite: true })
      }
      if (!isCurrentResult(item, result)) return null
      item.savedPath = outcome.path
      if (!quiet) toast(t('result.saved', { path: outcome.path }))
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
    const dest = await save({
      defaultPath: item.info.name,
      filters: [{ name: ext.toUpperCase(), extensions: [ext] }],
    })
    if (!dest || !isCurrentResult(item, result)) return
    try {
      const path = await ipc.saveResultTo(result.path, dest)
      if (!isCurrentResult(item, result)) return
      item.savedPath = path
      toast(t('result.saved', { path }))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function saveAll(): Promise<void> {
    if (anyBusy) return
    let last: { item: Item; result: StagedResult; path: string } | null = null
    for (const item of items) {
      const result = item.result
      const path = await saveItem(item, true)
      if (result && path && isCurrentResult(item, result)) last = { item, result, path }
    }
    if (last && isCurrentResult(last.item, last.result)) {
      toast(t('result.saved', { path: last.path }))
      if (app.settings?.output.openFolderAfterSaveAll) void showInFolder(last.path)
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

  function onKey(e: KeyboardEvent): void {
    if (e.defaultPrevented) return
    if (isEditable(e.target)) return
    const action = actionFor(e)
    if (action === 'back' && anyBusy) {
      cancelJobs()
      e.preventDefault()
      e.stopPropagation()
      return
    }
    const item = current
    switch (action) {
      case 'undo':
        if (!anyBusy) history.undo()
        break
      case 'redo':
        if (!anyBusy) history.redo()
        break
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

  function removeItem(i: number): void {
    if (anyBusy) return
    items.splice(i, 1)
    history.clear()
    if (selected >= items.length) selected = Math.max(0, items.length - 1)
  }
</script>

<svelte:window onkeydowncapture={onKey} onpointermove={moveDrag} onpointerup={(e) => stopDrag(e.pointerId)} onpointercancel={(e) => stopDrag(e.pointerId)} />

<div class="tool">
  <!-- file list -->
  <aside class="files">
    {#each items as item, i (item.info.path + i)}
      <div class="file" class:active={i === selected}>
        <button class="pick" onclick={() => (selected = i)}>
          <img src={ipc.fileUrl(item.result?.path ?? item.info.path)} alt="" />
          <span class="fname">{item.info.name}</span>
          {#if item.busy}<span class="bar" style="--p: {item.progress * 100}%"></span>{/if}
        </button>
        <button class="btn ghost x" title={t('files.remove')} disabled={anyBusy} onclick={() => removeItem(i)}>×</button>
      </div>
    {/each}
  </aside>

  <!-- preview -->
  <main class="preview">
    {#if !current}
      <p class="empty muted">{t('files.empty')}</p>
    {:else if current.result}
      <CompareSlider before={ipc.fileUrl(current.info.path)} after={ipc.fileUrl(current.result.path)} />
    {:else}
      <img class="single" src={ipc.fileUrl(current.info.path)} alt={current.info.name} />
    {/if}
  </main>

  <!-- parameters -->
  <aside class="panel">
    {#if current}
      <p class="muted small">{t('resize.original', { w: current.info.width ?? 0, h: current.info.height ?? 0 })}</p>

      <div class="row">
        <label>
          <span class="label">{t('resize.width')}</span>
          <input
            class="field"
            type="number"
            min="1"
            max={current.info.width}
            disabled={anyBusy}
            value={current.width}
            onchange={(e) => {
              setWidth(current, e.currentTarget.valueAsNumber)
              e.currentTarget.value = String(current.width)
            }}
            onkeydown={(e) => {
              if (e.key !== 'Enter') return
              setWidth(current, e.currentTarget.valueAsNumber)
              e.currentTarget.value = String(current.width)
              e.preventDefault()
              void run(current)
            }}
          />
        </label>
        <label>
          <span class="label">{t('resize.height')}</span>
          <input
            class="field"
            type="number"
            min="1"
            max={current.info.height}
            disabled={anyBusy}
            value={current.height}
            onchange={(e) => {
              setHeight(current, e.currentTarget.valueAsNumber)
              e.currentTarget.value = String(current.height)
            }}
            onkeydown={(e) => {
              if (e.key !== 'Enter') return
              setHeight(current, e.currentTarget.valueAsNumber)
              e.currentTarget.value = String(current.height)
              e.preventDefault()
              void run(current)
            }}
          />
        </label>
      </div>

      <label>
        <span class="label">{t('resize.percent')}</span>
        <input
          class="field"
          type="number"
          min="0.01"
          max="100"
          step="any"
          disabled={anyBusy}
          value={percentFor(current)}
          onchange={(e) => {
            setPercent(current, e.currentTarget.valueAsNumber)
            e.currentTarget.value = String(percentFor(current))
          }}
          onkeydown={(e) => {
            if (e.key !== 'Enter') return
            setPercent(current, e.currentTarget.valueAsNumber)
            e.currentTarget.value = String(percentFor(current))
            e.preventDefault()
            void run(current)
          }}
        />
      </label>
      <p class="muted small">{t('resize.percentHint')}</p>

      <label class="check">
        <input type="checkbox" checked={keepAspect} disabled={anyBusy} onchange={(e) => setKeepAspect(e.currentTarget.checked)} />
        {t('resize.keepAspect')}
      </label>

      <div class="row">
        <button class="btn" disabled={anyBusy} onclick={() => fraction(2)}>{t('resize.half')}</button>
        <button class="btn" disabled={anyBusy} onclick={() => fraction(4)}>{t('resize.quarter')}</button>
      </div>
      <p class="muted small">{t('resize.fractionHint')}</p>

      <label>
        <span class="label">{t('resize.filter')}</span>
        <select class="field" value={filter} disabled={anyBusy} onchange={(e) => setFilter(e.currentTarget.value as ResizeFilter)}>
          {#each FILTERS as f (f)}
            <option value={f}>{t(`resize.filter.${f}`)}</option>
          {/each}
        </select>
      </label>

      {#if current.info.pixelArtHint && filter !== 'nearest'}
        <p class="muted small">
          {t('resize.pixelArtHint')}
          <button class="btn" disabled={anyBusy} onclick={() => setFilter('nearest')}>{t('resize.useNearest')}</button>
        </p>
      {/if}

      <button class="btn primary" disabled={anyBusy} onclick={() => run(current)}>{t('action.run')}</button>

      {#if activeJob}
        <JobProgress
          fileName={activeJob.info.name}
          fraction={activeJob.progress}
          cancelling={activeJob.cancelling}
          onCancel={cancelJobs}
        />
      {/if}

      {#if current.error}
        <p class="error-text small">{errorText(current.error)}</p>
      {/if}

      {#if current.result}
        <div class="result">
          <span>
            {t('result.size', {
              w: current.result.width ?? 0,
              h: current.result.height ?? 0,
              size: formatBytes(current.result.bytes),
            })}
            <span class="muted">{formatDelta(current.info.bytes, current.result.bytes)}</span>
          </span>
          <div class="actions">
            <button class="btn primary" disabled={current.busy} onclick={() => saveItem(current)}>{t('action.save')} <kbd>Ctrl+S</kbd></button>
            <button class="btn" disabled={current.busy} onclick={() => saveAs(current)}>{t('action.saveAs')}</button>
            <button class="btn" disabled={current.busy} onclick={() => copy(current)}>{t('action.copy')} <kbd>Ctrl+C</kbd></button>
            <button class="btn drag-file" disabled={current.busy} onpointerdown={(e) => startDrag(e, current.result!.path)} onlostpointercapture={(e) => stopDrag(e.pointerId)}>{t('action.dragFile')}</button>
            {#if current.savedPath}
              <button class="btn" onclick={() => showInFolder(current.savedPath!)}>{t('action.showInFolder')}</button>
            {/if}
            {#if items.length > 1}
              <button class="btn" disabled={anyBusy} onclick={saveAll}>{t('action.saveAll')} <kbd>Ctrl+Alt+S</kbd></button>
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
    grid-template-columns: 220px 1fr 290px;
    height: 100%;
    min-height: 0;
  }

  .files {
    overflow: auto;
    padding: 10px;
    border-inline-end: 1px solid var(--border-1);
  }

  .file {
    position: relative;
    display: flex;
    align-items: center;
    margin-bottom: 6px;
    border-radius: var(--r-md);
    border: 1px solid transparent;
  }

  .file.active {
    border-color: var(--accent);
    background: var(--accent-soft);
  }

  .pick {
    position: relative;
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 1;
    min-width: 0;
    padding: 6px;
    border: 0;
    background: none;
    text-align: start;
    cursor: pointer;
  }

  .pick img {
    width: 40px;
    height: 40px;
    object-fit: cover;
    border-radius: var(--r-sm);
    background: var(--surface-2);
  }

  .fname {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--fs-sm);
  }

  .bar {
    position: absolute;
    left: 6px;
    right: 6px;
    bottom: 2px;
    height: 2px;
    background: linear-gradient(to right, var(--accent) var(--p), var(--border-1) var(--p));
  }

  .x {
    height: 26px;
    padding: 0 8px;
  }

  .preview {
    display: grid;
    place-items: center;
    min-width: 0;
    min-height: 0;
    padding: 16px;
    /* Checkerboard so transparency is visible. */
    background-color: var(--bg-0);
    background-image:
      linear-gradient(45deg, var(--overlay-1) 25%, transparent 25%, transparent 75%, var(--overlay-1) 75%),
      linear-gradient(45deg, var(--overlay-1) 25%, transparent 25%, transparent 75%, var(--overlay-1) 75%);
    background-size: 16px 16px;
    background-position: 0 0, 8px 8px;
  }

  .single {
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
  }

  .empty {
    max-width: 280px;
    text-align: center;
  }

  .panel {
    display: flex;
    flex-direction: column;
    gap: 12px;
    overflow: auto;
    padding: 16px;
    border-inline-start: 1px solid var(--border-1);
    background: var(--panel);
  }

  .panel label {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .panel label.check {
    flex-direction: row;
    align-items: center;
    gap: 8px;
  }

  .row {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
  }

  .row .field {
    width: 100%;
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
    border-top: 1px solid var(--border-1);
  }

  .actions {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .drag-file { cursor: grab; }
</style>

<!--
  Upscale (docs/tools/upscale.md): Real-ESRGAN on the graphics card, the
  Upscayl way, with the exact 1.5×–8× scale done after the model.

    file list (left) · zoomable before/after (center) · model + scale (right)

  Needs the realesrgan pack; until it is installed the panel offers it.
  No live estimate: a run takes seconds on the GPU, so it starts on demand.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { save } from '@tauri-apps/plugin-dialog'
  import { confirm } from '../../lib/stores/confirm.svelte'
  import { revealItemInDir } from '@tauri-apps/plugin-opener'

  import CompareCanvas from '../../lib/components/CompareCanvas.svelte'
  import AddFilesButton from '../../lib/components/AddFilesButton.svelte'
  import BatchBar from '../../lib/components/BatchBar.svelte'
  import EmptyIntake from '../../lib/components/EmptyIntake.svelte'
  import JobProgress from '../../lib/components/JobProgress.svelte'
  import SawBar from '../../lib/components/SawBar.svelte'
  import PackGate from '../../lib/components/PackGate.svelte'
  import { Batch, batchPrefs, type Outcome } from '../../lib/batch.svelte'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { actionFor, isEditable, keyLabel } from '../../lib/keys'
  import { formatBytes } from '../../lib/format'
  import { app, onFiles, screenGuard, takePending, toast, toastSaved } from '../../lib/stores/app.svelte'
  import type { FileInfo, MoryError, StagedResult, UpscaleModel, UpscaleParams } from '../../lib/types'

  interface Item {
    info: FileInfo
    result: StagedResult | null
    savedPath: string | null
    error: MoryError | null
    busy: boolean
    cancelling: boolean
    jobId: string | null
    progress: number
  }

  const SCALE_MIN = 1.5
  const SCALE_MAX = 8
  const SCALE_STEP = 0.5

  let items = $state<Item[]>([])
  let selected = $state(0)
  let models = $state<UpscaleModel[]>([])
  let packReady = $state<boolean | null>(null)
  let model = $state('realesrgan-x4plus')
  let scale = $state(4)
  let tta = $state(false)
  let batch = $state<Batch | null>(null)
  let dragStart: { x: number; y: number; path: string; pointerId: number; button: HTMLButtonElement } | null = null
  const cancelledJobIds = new Set<string>()

  const current = $derived(items[selected])
  const activeJob = $derived(items.find((item) => item.busy))
  const batchRunning = $derived(batch !== null && !batch.finished)
  const busy = $derived(activeJob !== undefined || batchRunning)
  const resultSize = $derived.by(() => {
    const w = current?.info.width
    const h = current?.info.height
    if (!w || !h) return null
    return { w: Math.max(1, Math.round(w * scale)), h: Math.max(1, Math.round(h * scale)) }
  })

  // ---- intake -----------------------------------------------------------------

  function add(files: FileInfo[]): void {
    for (const info of files) {
      if (info.kind !== 'image' || info.width === null || info.height === null) {
        toast(t('files.unsupported', { name: info.name, ext: info.ext }))
        continue
      }
      items.push({ info, result: null, savedPath: null, error: null, busy: false, cancelling: false, jobId: null, progress: 0 })
    }
    if (items.length > 0 && selected >= items.length) selected = items.length - 1
  }

  async function loadModels(): Promise<void> {
    try {
      const [packs, list] = await Promise.all([ipc.listPacks(), ipc.upscaleModels()])
      packReady = !!packs.find((p) => p.id === 'realesrgan')?.installed
      models = list
      if (list.length > 0 && !list.some((m) => m.name === model)) model = list[0]!.name
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  onMount(() => {
    add(takePending())
    void loadModels()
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

  /** Any setting change makes the existing results stale. */
  function changed(): void {
    for (const item of items) {
      if (item.busy) continue
      item.result = null
      item.savedPath = null
      item.error = null
    }
  }

  function modelLabel(m: UpscaleModel): string {
    const key = `upscale.model.${m.name}`
    const known = t(key)
    if (m.builtin && known !== key) return known
    return m.builtin ? m.name : t('upscale.customModel', { name: m.name })
  }

  // ---- running ----------------------------------------------------------------

  function params(): UpscaleParams {
    return { model, scale, tta }
  }

  async function run(item: Item): Promise<void> {
    if (busy || !packReady) return
    await work(item)
  }

  /** One file, no matter what else runs: the batch queue runs several. */
  async function work(item: Item): Promise<Outcome> {
    item.busy = true
    item.cancelling = false
    item.error = null
    item.savedPath = null
    item.progress = 0
    const jobId = ipc.newJobId('upscale')
    item.jobId = jobId
    try {
      const result = await ipc.upscaleImage(jobId, item.info.path, params())
      if (cancelledJobIds.has(jobId)) {
        item.error = { code: 'cancelled', message: 'cancelled' }
        return { kind: 'cancelled' }
      }
      item.result = result
      return { kind: 'done', bytesIn: item.info.bytes, bytesOut: result.bytes }
    } catch (e) {
      const cancelled = cancelledJobIds.has(jobId) || ipc.asMoryError(e).code === 'cancelled'
      item.error = cancelled ? { code: 'cancelled', message: 'cancelled' } : ipc.asMoryError(e)
      return cancelled ? { kind: 'cancelled' } : { kind: 'failed', error: item.error }
    } finally {
      cancelledJobIds.delete(jobId)
      item.busy = false
      item.cancelling = false
      item.jobId = null
    }
  }

  /** Every file not done yet through the batch queue (Phase 12). */
  async function runAll(): Promise<void> {
    if (busy || !packReady) return
    const queue = new Batch('upscale', cancelJobs)
    batch = queue
    await queue.run(
      items
        .filter((item) => !item.result)
        .map((item) => ({
          name: item.info.name,
          path: item.info.path,
          run: async () => {
            const outcome = await work(item)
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
    const args = {
      staged: result.path,
      source: item.info.path,
      tool: 'upscale' as const,
      width: result.width,
      height: result.height,
      overwrite: false,
      unattended,
    }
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
    const ext = result.path.split('.').pop() ?? 'png'
    const dest = await save({ defaultPath: item.info.name.replace(/\.[^.]+$/, `.${ext}`), filters: [{ name: ext.toUpperCase(), extensions: [ext] }] })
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
        <button class="pick" onclick={() => (selected = i)}>
          <img src={ipc.fileUrl(item.info.path)} alt="" loading="lazy" decoding="async" />
          <span class="meta">
            <span class="fname">{item.info.name}</span>
            <span class="status small">
              {#if item.result}
                {item.info.width} × {item.info.height} → {item.result.width} × {item.result.height}
              {:else if item.error}
                <span class="error-text">{errorText(item.error)}</span>
              {:else}
                <span class="muted">{item.info.width} × {item.info.height}</span>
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

  <!-- preview -->
  <main class="preview well">
    {#if packReady === false}
      <PackGate bundles={['upscale']} reason={t('upscale.needsPack')} onChange={() => void loadModels()} />
    {:else if !current}
      <div class="empty"><EmptyIntake /></div>
    {:else}
      <CompareCanvas
        before={current.info.path}
        after={current.result?.path ?? null}
        width={current.info.width ?? 1}
        height={current.info.height ?? 1}
      />
    {/if}
  </main>

  <!-- settings -->
  <aside class="panel plate rusted beam-l">
    {#if packReady === false}
      <!-- the plate in the middle asks for the pack -->
    {:else if current}
      {#if models.length === 0}
        <p class="error-text small">{t('upscale.noModels')}</p>
      {:else}
        <label>
          <span class="label">{t('upscale.model')}</span>
          <select class="field" bind:value={model} disabled={busy} onchange={changed}>
            {#each models as m (m.dir + m.name)}
              <option value={m.name}>{modelLabel(m)}</option>
            {/each}
          </select>
        </label>
      {/if}

      <label>
        <span class="label row-label">
          {t('upscale.scale')}
          <span class="value">{scale}×</span>
        </span>
        <input type="range" min={SCALE_MIN} max={SCALE_MAX} step={SCALE_STEP} value={scale} disabled={busy}
          oninput={(e) => {
            scale = e.currentTarget.valueAsNumber
            changed()
          }} />
      </label>
      {#if resultSize}
        <p class="small">{t('upscale.result', { w: resultSize.w, h: resultSize.h })}</p>
      {/if}

      <label class="check">
        <input type="checkbox" bind:checked={tta} disabled={busy} onchange={changed} />
        {t('upscale.tta')}
      </label>

      <button class="btn primary" title={t('upscale.runTip')} disabled={busy || models.length === 0} onclick={() => run(current)}>
        {t('upscale.run')}
      </button>
      {#if items.length > 1}
        <button class="btn" disabled={busy || models.length === 0} onclick={runAll}>{t('upscale.runAll')}</button>
      {/if}
      {#if items.length > 1 || batch}
        <BatchBar {batch} onClose={() => (batch = null)} />
      {/if}

      {#if activeJob && !batchRunning}
        <JobProgress fileName={activeJob.info.name} fraction={activeJob.progress} cancelling={activeJob.cancelling} onCancel={cancelJobs} />
      {/if}

      {#if current.error}
        <p class="error-text small">{errorText(current.error)}</p>
      {/if}

      {#if current.result}
        <div class="result">
          <span>{t('result.size', { w: current.result.width ?? 0, h: current.result.height ?? 0, size: formatBytes(current.result.bytes) })}</span>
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

  .pick img {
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

  .preview {
    display: grid;
    min-width: 0;
    min-height: 0;
  }

  .empty {
    align-self: center;
    justify-self: center;
    max-width: 280px;
    text-align: center;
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

  .row-label {
    display: flex;
    justify-content: space-between;
  }

  .value {
    font-variant-numeric: tabular-nums;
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
    box-shadow: inset 0 1px 0 var(--steel-1), inset 0 2px 0 var(--steel-4);
  }

  .actions {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .drag-file { cursor: grab; }
</style>

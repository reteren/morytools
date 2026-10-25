<!--
  Upscale (docs/tools/upscale.md): Real-ESRGAN on the graphics card, the
  Upscayl way, with exact 2× / 3× / 4× / width / height done after the model.

    file list (left) · zoomable before/after (center) · model + scale (right)

  Needs the realesrgan pack; until it is installed the panel offers it.
  No live estimate: a run takes seconds on the GPU, so it starts on demand.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { ask, save } from '@tauri-apps/plugin-dialog'
  import { revealItemInDir } from '@tauri-apps/plugin-opener'

  import CompareCanvas from '../../lib/components/CompareCanvas.svelte'
  import EmptyIntake from '../../lib/components/EmptyIntake.svelte'
  import JobProgress from '../../lib/components/JobProgress.svelte'
  import PackCard from '../../lib/components/PackCard.svelte'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { actionFor, isEditable } from '../../lib/keys'
  import { formatBytes } from '../../lib/format'
  import { evalNumber, numeric } from '../../lib/numeric'
  import { app, onFiles, takePending, toast } from '../../lib/stores/app.svelte'
  import type { FileInfo, MoryError, StagedResult, UpscaleModel, UpscaleParams, UpscaleTarget } from '../../lib/types'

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

  type Mode = 'factor' | 'width' | 'height'
  const FACTORS = [2, 3, 4]

  let items = $state<Item[]>([])
  let selected = $state(0)
  let models = $state<UpscaleModel[]>([])
  let packReady = $state<boolean | null>(null)
  let model = $state('realesrgan-x4plus')
  let mode = $state<Mode>('factor')
  let factor = $state(4)
  let side = $state(2048)
  let double = $state(false)
  let tta = $state(false)
  let tile = $state(app.settings?.performance.upscaleTile ?? 0)
  let gpu = $state<number | null>(app.settings?.performance.gpuIndex ?? null)
  let batchCancelled = false
  let dragStart: { x: number; y: number; path: string; pointerId: number; button: HTMLButtonElement } | null = null
  const cancelledJobIds = new Set<string>()

  const current = $derived(items[selected])
  const activeJob = $derived(items.find((item) => item.busy))
  const busy = $derived(activeJob !== undefined)
  const target = $derived<UpscaleTarget>(mode === 'factor' ? { kind: 'factor', value: factor } : { kind: mode, value: side })
  const resultSize = $derived.by(() => {
    const w = current?.info.width
    const h = current?.info.height
    if (!w || !h) return null
    if (target.kind === 'factor') return { w: w * target.value, h: h * target.value }
    if (target.kind === 'width') return { w: target.value, h: Math.round((h * target.value) / w) }
    return { w: Math.round((w * target.value) / h), h: target.value }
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
      cancelJobs()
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
    return { model, target, double, tta, tile: Math.max(0, Math.round(tile) || 0), gpu }
  }

  async function run(item: Item): Promise<void> {
    if (busy || !packReady) return
    item.busy = true
    item.cancelling = false
    item.error = null
    item.savedPath = null
    item.progress = 0
    const jobId = ipc.newJobId('upscale')
    item.jobId = jobId
    try {
      const result = await ipc.upscaleImage(jobId, item.info.path, params())
      if (cancelledJobIds.has(jobId)) item.error = { code: 'cancelled', message: 'cancelled' }
      else item.result = result
    } catch (e) {
      item.error = cancelledJobIds.has(jobId) ? { code: 'cancelled', message: 'cancelled' } : ipc.asMoryError(e)
    } finally {
      cancelledJobIds.delete(jobId)
      item.busy = false
      item.cancelling = false
      item.jobId = null
    }
  }

  async function runAll(): Promise<void> {
    if (busy) return
    batchCancelled = false
    for (const item of [...items]) {
      if (batchCancelled) break
      if (!item.result) await run(item)
    }
  }

  function cancelJobs(): void {
    batchCancelled = true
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

  async function saveItem(item: Item, quiet = false): Promise<string | null> {
    if (!item.result || item.busy) return null
    const result = item.result
    const args = {
      staged: result.path,
      source: item.info.path,
      tool: 'upscale' as const,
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
    const ext = result.path.split('.').pop() ?? 'png'
    const dest = await save({ defaultPath: item.info.name.replace(/\.[^.]+$/, `.${ext}`), filters: [{ name: ext.toUpperCase(), extensions: [ext] }] })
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
    if (busy) return
    let last: string | null = null
    for (const item of items) last = (await saveItem(item, true)) ?? last
    if (last) {
      toast(t('result.saved', { path: last }))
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

  function onKey(e: KeyboardEvent): void {
    if (e.defaultPrevented || isEditable(e.target)) return
    const action = actionFor(e)
    if (action === 'back' && busy) {
      cancelJobs()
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
  <aside class="files">
    {#each items as item, i (item.info.path + i)}
      <div class="file" class:active={i === selected}>
        <button class="pick" onclick={() => (selected = i)}>
          <img src={ipc.fileUrl(item.info.path)} alt="" />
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
          {#if item.busy}<span class="bar" style="--p: {item.progress * 100}%"></span>{/if}
        </button>
        <button class="btn ghost x" title={t('files.remove')} disabled={busy} onclick={() => removeItem(i)}>×</button>
      </div>
    {/each}
  </aside>

  <!-- preview -->
  <main class="preview">
    {#if !current}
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
  <aside class="panel">
    {#if packReady === false}
      <p class="small">{t('upscale.needsPack')}</p>
      <PackCard id="realesrgan" onChange={() => void loadModels()} />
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

      <span class="label">{t('upscale.scale')}</span>
      <div class="segments">
        {#each FACTORS as f (f)}
          <button
            class="btn"
            class:primary={mode === 'factor' && factor === f}
            disabled={busy}
            onclick={() => {
              mode = 'factor'
              factor = f
              changed()
            }}>{f}×</button
          >
        {/each}
        {#each ['width', 'height'] as const as m (m)}
          <button
            class="btn"
            class:primary={mode === m}
            disabled={busy}
            onclick={() => {
              mode = m
              changed()
            }}>{t(`upscale.target.${m}`)}</button
          >
        {/each}
      </div>
      {#if mode !== 'factor'}
        <input
          class="field"
          type="text" inputmode="decimal" use:numeric
          min="1"
          max="32768"
          disabled={busy}
          value={side}
          onchange={(e) => {
            const v = evalNumber(e.currentTarget.value)
            if (Number.isFinite(v) && v >= 1) side = Math.min(32768, Math.round(v))
            e.currentTarget.value = String(side)
            changed()
          }}
        />
      {/if}
      {#if resultSize}
        <p class="small">{t('upscale.result', { w: resultSize.w, h: resultSize.h })}</p>
      {/if}

      <label class="check">
        <input type="checkbox" bind:checked={double} disabled={busy} onchange={changed} />
        {t('upscale.double')}
      </label>
      <label class="check">
        <input type="checkbox" bind:checked={tta} disabled={busy} onchange={changed} />
        {t('upscale.tta')}
      </label>
      <div class="row">
        <label>
          <span class="label">{t('upscale.tile')}</span>
          <input class="field" type="text" inputmode="decimal" use:numeric min="0" step="32" value={tile}
            disabled={busy}
            onchange={(e) => {
              const v = evalNumber(e.currentTarget.value)
              if (Number.isFinite(v) && v >= 0) tile = Math.round(v)
              e.currentTarget.value = String(tile)
              changed()
            }} />
        </label>
        <label>
          <span class="label">{t('upscale.gpu')}</span>
          <input
            class="field"
            type="text" inputmode="decimal" use:numeric
            min="0"
            disabled={busy}
            value={gpu ?? ''}
            onchange={(e) => {
              const v = evalNumber(e.currentTarget.value)
              gpu = Number.isFinite(v) && v >= 0 ? Math.round(v) : null
              changed()
            }}
          />
        </label>
      </div>

      <button class="btn primary" title={t('upscale.runTip')} disabled={busy || models.length === 0} onclick={() => run(current)}>
        {t('upscale.run')}
      </button>
      {#if items.length > 1}
        <button class="btn" disabled={busy || models.length === 0} onclick={runAll}>{t('upscale.runAll')}</button>
      {/if}

      {#if activeJob}
        <JobProgress fileName={activeJob.info.name} fraction={activeJob.progress} cancelling={activeJob.cancelling} onCancel={cancelJobs} />
      {/if}

      {#if current.error}
        <p class="error-text small">{errorText(current.error)}</p>
      {/if}

      {#if current.result}
        <div class="result">
          <span>{t('result.size', { w: current.result.width ?? 0, h: current.result.height ?? 0, size: formatBytes(current.result.bytes) })}</span>
          <div class="actions">
            <button class="btn primary" disabled={current.busy} onclick={() => saveItem(current)}>{t('action.save')} <kbd>Ctrl+S</kbd></button>
            <button class="btn" disabled={current.busy} onclick={() => saveAs(current)}>{t('action.saveAs')}</button>
            <button class="btn" disabled={current.busy} onclick={() => copy(current)}>{t('action.copy')} <kbd>Ctrl+C</kbd></button>
            <button class="btn drag-file" disabled={current.busy} onpointerdown={(e) => startDrag(e, current.result!.path)} onlostpointercapture={(e) => stopDrag(e.pointerId)}>{t('action.dragFile')}</button>
            {#if current.savedPath}
              <button class="btn" onclick={() => showInFolder(current.savedPath!)}>{t('action.showInFolder')}</button>
            {/if}
            {#if items.length > 1}
              <button class="btn" disabled={busy} onclick={saveAll}>{t('action.saveAll')} <kbd>Ctrl+Alt+S</kbd></button>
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
    flex: none;
    width: 40px;
    height: 40px;
    object-fit: cover;
    border-radius: var(--r-sm);
    background: var(--surface-2);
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
    padding: 16px;
    border-inline-start: 1px solid var(--border-1);
    background: var(--panel);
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

  .segments {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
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

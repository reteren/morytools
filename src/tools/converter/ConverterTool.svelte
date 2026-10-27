<!--
  Converter (docs/tools/converter.md), level 10a: pictures from format to
  format, built in.

    file list (left) · the picture, original or result (center) · target format and its options (right)

  The formats a file converts into come from Rust (`convert_targets`), so the
  panel only offers real pairs. Many files → one format: "Convert all"; a file
  already in the target format is left as it is.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { ask, save } from '@tauri-apps/plugin-dialog'
  import { revealItemInDir } from '@tauri-apps/plugin-opener'

  import Dropdown from '../../lib/components/Dropdown.svelte'
  import EmptyIntake from '../../lib/components/EmptyIntake.svelte'
  import JobProgress from '../../lib/components/JobProgress.svelte'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { actionFor, isEditable } from '../../lib/keys'
  import { formatBytes } from '../../lib/format'
  import { evalNumber, numeric } from '../../lib/numeric'
  import { app, onFiles, takePending, toast } from '../../lib/stores/app.svelte'
  import type { ConvertParams, DdsFormat, FileInfo, MoryError, StagedResult } from '../../lib/types'

  interface Item {
    info: FileInfo
    targets: string[]
    result: StagedResult | null
    savedPath: string | null
    error: MoryError | null
    busy: boolean
    cancelling: boolean
    jobId: string | null
    progress: number
  }

  /** What the WebView can show; the rest gets a card instead of a picture. */
  const SHOWABLE = ['png', 'jpg', 'jpeg', 'jfif', 'webp', 'avif', 'gif', 'bmp', 'ico', 'svg']

  let items = $state<Item[]>([])
  let order = $state<string[]>([])
  let selected = $state(0)
  let target = $state('png')
  let showResult = $state(true)
  let params = $state<ConvertParams>({
    jpegQuality: 90,
    background: [255, 255, 255],
    webpLossless: false,
    webpQuality: 85,
    avifQuality: 70,
    avifSpeed: 6,
    ddsFormat: 'bc7',
    ddsMipmaps: true,
    svgScale: 1,
  })
  let batchCancelled = false
  let dragStart: { x: number; y: number; path: string; pointerId: number; button: HTMLButtonElement } | null = null
  const cancelledJobIds = new Set<string>()

  const current = $derived(items[selected])
  const activeJob = $derived(items.find((item) => item.busy))
  const busy = $derived(activeJob !== undefined)
  /** Every format any file in the list converts into, in Rust's order. */
  const formats = $derived(order.filter((f) => items.some((i) => i.targets.includes(f))))
  const hasSvg = $derived(items.some((i) => i.info.ext === 'svg'))
  const backgroundHex = $derived('#' + params.background.map((v) => v.toString(16).padStart(2, '0')).join(''))
  const shown = $derived.by(() => {
    if (!current) return null
    if (showResult && current.result) return { path: current.result.path, ext: target }
    return { path: current.info.path, ext: current.info.ext }
  })

  // ---- intake -----------------------------------------------------------------

  async function add(files: FileInfo[]): Promise<void> {
    for (const info of files) {
      const targets = await ipc.convertTargets(info.ext)
      if (targets.length === 0) {
        toast(t('files.unsupported', { name: info.name, ext: info.ext }))
        continue
      }
      items.push({ info, targets, result: null, savedPath: null, error: null, busy: false, cancelling: false, jobId: null, progress: 0 })
    }
    if (items.length > 0 && selected >= items.length) selected = items.length - 1
    const first = order.find((f) => items.some((i) => i.targets.includes(f)))
    if (first && !items.some((i) => i.targets.includes(target))) target = first
  }

  onMount(() => {
    void ipc.convertFormats().then((list) => (order = list))
    void add(takePending())
    const offFiles = onFiles((files) => void add(files))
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

  function setTarget(f: string): void {
    target = f
    changed()
  }

  function setNumber(e: Event, min: number, max: number, apply: (v: number) => void): void {
    const v = evalNumber((e.currentTarget as HTMLInputElement).value)
    if (Number.isFinite(v)) apply(Math.min(max, Math.max(min, v)))
    changed()
  }

  function setBackground(hex: string): void {
    const n = parseInt(hex.slice(1), 16)
    params.background = [(n >> 16) & 255, (n >> 8) & 255, n & 255]
    changed()
  }

  // ---- running ----------------------------------------------------------------

  async function run(item: Item): Promise<void> {
    if (busy) return
    if (!item.targets.includes(target)) {
      item.error = { code: 'unsupported', message: target }
      return
    }
    item.busy = true
    item.cancelling = false
    item.error = null
    item.savedPath = null
    item.progress = 0
    const jobId = ipc.newJobId('converter')
    item.jobId = jobId
    try {
      const result = await ipc.convertFile(jobId, item.info.path, target, $state.snapshot(params))
      if (cancelledJobIds.has(jobId)) item.error = { code: 'cancelled', message: 'cancelled' }
      else {
        item.result = result
        showResult = true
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

  async function runAll(): Promise<void> {
    if (busy) return
    batchCancelled = false
    for (const item of [...items]) {
      if (batchCancelled) break
      // A file already in the target format stays as it is.
      if (!item.result && item.targets.includes(target)) await run(item)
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
    const args = { staged: result.path, source: item.info.path, tool: 'converter' as const, width: result.width, height: result.height, overwrite: false }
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
    const ext = result.path.split('.').pop() ?? target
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

{#snippet slider(label: string, value: number, min: number, max: number, apply: (v: number) => void)}
  <label class="field-row">
    <span class="row-head small">{label} <span class="mono">{value}</span></span>
    <input type="range" {min} {max} step="1" {value} disabled={busy}
      oninput={(e) => { apply(e.currentTarget.valueAsNumber); changed() }} />
  </label>
{/snippet}

<div class="tool">
  <!-- files -->
  <aside class="files">
    {#each items as item, i (item.info.path + i)}
      <div class="file" class:active={i === selected}>
        <button class="pick" onclick={() => (selected = i)}>
          {#if SHOWABLE.includes(item.info.ext)}
            <img src={ipc.fileUrl(item.info.path)} alt="" />
          {:else}
            <span class="thumb">{item.info.ext.toUpperCase()}</span>
          {/if}
          <span class="meta">
            <span class="fname">{item.info.name}</span>
            <span class="status small">
              {#if item.error}
                <span class="error-text">{errorText(item.error)}</span>
              {:else if item.result}
                → {target.toUpperCase()} · {formatBytes(item.result.bytes)}
              {:else if !item.targets.includes(target)}
                <span class="muted">{t('convert.alreadyIn', { format: target.toUpperCase() })}</span>
              {:else}
                <span class="muted">{item.info.ext.toUpperCase()} · {formatBytes(item.info.bytes)}</span>
              {/if}
            </span>
          </span>
          {#if item.busy}<span class="bar" style="--p: {item.progress * 100}%"></span>{/if}
        </button>
        <button class="btn ghost x" title={t('files.remove')} disabled={busy} onclick={() => removeItem(i)}>×</button>
      </div>
    {/each}
  </aside>

  <!-- picture -->
  <main class="preview">
    {#if !current || !shown}
      <div class="empty"><EmptyIntake /></div>
    {:else}
      {#if current.result}
        <div class="switch" role="group">
          <button class="btn" class:primary={!showResult} onclick={() => (showResult = false)}>{t('convert.original')}</button>
          <button class="btn" class:primary={showResult} onclick={() => (showResult = true)}>{t('convert.result')}</button>
        </div>
      {/if}
      {#if SHOWABLE.includes(shown.ext)}
        {#key shown.path}
          <img class="picture" src={ipc.fileUrl(shown.path)} alt="" />
        {/key}
      {:else}
        <div class="card">
          <span class="big">{shown.ext.toUpperCase()}</span>
          <span class="muted small">{t('convert.noPreview')}</span>
        </div>
      {/if}
    {/if}
  </main>

  <!-- target and options -->
  <aside class="panel">
    {#if current}
      <span class="label">{t('convert.to')}</span>
      <div class="formats">
        {#each formats as f (f)}
          <button class="btn chip" class:primary={f === target} disabled={busy} onclick={() => setTarget(f)}>{f.toUpperCase()}</button>
        {/each}
      </div>
      <p class="small muted">{t(`convert.about.${target}`)}</p>

      {#if target === 'jpg'}
        {@render slider(t('convert.quality'), params.jpegQuality, 1, 100, (v) => (params.jpegQuality = v))}
      {:else if target === 'webp'}
        <label class="check"><input type="checkbox" bind:checked={params.webpLossless} disabled={busy} onchange={changed} /> {t('convert.lossless')}</label>
        {#if !params.webpLossless}
          {@render slider(t('convert.quality'), params.webpQuality, 0, 100, (v) => (params.webpQuality = v))}
        {/if}
      {:else if target === 'avif'}
        {@render slider(t('convert.quality'), params.avifQuality, 1, 100, (v) => (params.avifQuality = v))}
        {@render slider(t('convert.speed'), params.avifSpeed, 1, 10, (v) => (params.avifSpeed = v))}
      {:else if target === 'dds'}
        <Dropdown
          label={t('convert.ddsFormat')}
          value={params.ddsFormat}
          disabled={busy}
          options={(['bc7', 'bc3', 'bc1', 'rgba'] as DdsFormat[]).map((f) => ({ value: f, label: t(`convert.dds.${f}`) }))}
          onChange={(v) => { params.ddsFormat = v; changed() }}
        />
        <label class="check"><input type="checkbox" bind:checked={params.ddsMipmaps} disabled={busy} onchange={changed} /> {t('convert.mipmaps')}</label>
      {/if}
      {#if target === 'jpg' || target === 'hdr'}
        <label class="check">
          <input type="color" value={backgroundHex} disabled={busy} onchange={(e) => setBackground(e.currentTarget.value)} />
          {t('convert.background')}
        </label>
      {/if}
      {#if hasSvg}
        <label class="field-row">
          <span class="small">{t('convert.svgScale')}</span>
          <input class="field" type="text" inputmode="decimal" use:numeric min="0.01" max="64" step="0.5" value={params.svgScale}
            disabled={busy} onchange={(e) => setNumber(e, 0.01, 64, (v) => (params.svgScale = v))} />
        </label>
      {/if}

      <button class="btn primary" title={t('convert.runTip')} disabled={busy || !current.targets.includes(target)} onclick={() => run(current)}>
        {t('convert.run', { format: target.toUpperCase() })}
      </button>
      {#if items.length > 1}
        <button class="btn" disabled={busy} onclick={runAll}>{t('convert.runAll')}</button>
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

  .pick img,
  .thumb {
    flex: none;
    width: 40px;
    height: 40px;
    object-fit: cover;
    border-radius: var(--r-sm);
    background: var(--surface-2);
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
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 12px;
    min-width: 0;
    min-height: 0;
    padding: 16px;
  }

  .empty {
    margin: auto;
    max-width: 280px;
    text-align: center;
  }

  .switch {
    display: flex;
    gap: 6px;
  }

  .picture {
    flex: 1;
    min-height: 0;
    max-width: 100%;
    object-fit: contain;
  }

  .card {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    margin: auto;
    padding: 32px 40px;
    border: 1px solid var(--border-1);
    border-radius: var(--r-lg);
    background: var(--surface-1);
  }

  .big {
    font-size: var(--fs-xl);
    font-weight: 600;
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

  .panel > :global(*) {
    flex-shrink: 0;
  }

  .formats {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 6px;
  }

  .chip {
    padding: 0 6px;
    font-size: var(--fs-sm);
  }

  .field-row {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .row-head {
    display: flex;
    justify-content: space-between;
  }

  .mono {
    font-variant-numeric: tabular-nums;
  }

  label.check {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  input[type='color'] {
    width: 28px;
    height: 22px;
    padding: 0;
    border: 1px solid var(--border-2);
    border-radius: var(--r-xs);
    background: none;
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

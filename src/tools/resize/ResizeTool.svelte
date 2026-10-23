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
    result: StagedResult | null
    error: MoryError | null
    busy: boolean
    jobId: string | null
    progress: number
  }

  let items = $state<Item[]>([])
  let selected = $state(0)
  let keepAspect = $state(true)
  let filter = $state<ResizeFilter>('lanczos')
  let dragStart: { x: number; y: number; path: string } | null = null

  const current = $derived(items[selected])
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
        result: null,
        error: null,
        busy: false,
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
      offFiles()
      progress.then((un) => un())
    }
  })

  // ---- parameters -------------------------------------------------------------

  /** Same rule as `resize::proportional` in Rust: round, never 0. */
  function setWidth(item: Item, w: number): void {
    item.width = Math.max(1, Math.round(w) || 1)
    const { width: ow, height: oh } = item.info
    if (keepAspect && ow && oh) item.height = Math.max(1, Math.round((item.width * oh) / ow))
  }

  function setHeight(item: Item, h: number): void {
    item.height = Math.max(1, Math.round(h) || 1)
    const { width: ow, height: oh } = item.info
    if (keepAspect && ow && oh) item.width = Math.max(1, Math.round((item.height * ow) / oh))
  }

  // ---- running ----------------------------------------------------------------

  async function run(item: Item): Promise<void> {
    if (item.busy) return
    item.busy = true
    item.error = null
    item.progress = 0
    item.jobId = ipc.newJobId('resize')
    try {
      item.result = await ipc.resizeImage(item.jobId, item.info.path, {
        width: item.width,
        height: item.height,
        filter,
      })
    } catch (e) {
      item.error = ipc.asMoryError(e)
      item.result = null
    } finally {
      item.busy = false
      item.jobId = null
    }
  }

  /** 1/2 and 1/4: the one batch action of this tool (answer 7). */
  async function fraction(divisor: number): Promise<void> {
    for (const item of items) {
      item.width = Math.max(1, Math.floor((item.info.width ?? 1) / divisor))
      item.height = Math.max(1, Math.floor((item.info.height ?? 1) / divisor))
    }
    for (const item of items) await run(item)
  }

  // ---- saving -----------------------------------------------------------------

  async function saveItem(item: Item, quiet = false): Promise<string | null> {
    if (!item.result) return null
    const args = {
      staged: item.result.path,
      source: item.info.path,
      tool: 'resize' as const,
      width: item.result.width,
      height: item.result.height,
      overwrite: false,
    }
    try {
      let outcome = await ipc.saveResult(args)
      if (outcome.kind === 'exists') {
        const yes = await ask(t('result.exists', { path: outcome.path }), { kind: 'warning', okLabel: t('action.overwrite') })
        if (!yes) return null
        outcome = await ipc.saveResult({ ...args, overwrite: true })
      }
      if (!quiet) toast(t('result.saved', { path: outcome.path }))
      return outcome.path
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
      return null
    }
  }

  async function saveAs(item: Item): Promise<void> {
    if (!item.result) return
    const ext = item.info.ext
    const dest = await save({
      defaultPath: item.info.name,
      filters: [{ name: ext.toUpperCase(), extensions: [ext] }],
    })
    if (!dest) return
    try {
      const path = await ipc.saveResultTo(item.result.path, dest)
      toast(t('result.saved', { path }))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function saveAll(): Promise<void> {
    let last: string | null = null
    for (const item of items) last = (await saveItem(item, true)) ?? last
    if (last) {
      toast(t('result.saved', { path: last }))
      if (app.settings?.output.openFolderAfterSaveAll) revealItemInDir(last).catch(() => {})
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

  function startDrag(e: PointerEvent, path: string): void {
    if (e.button !== 0 || e.pointerType !== 'mouse') return
    e.preventDefault()
    dragStart = { x: e.clientX, y: e.clientY, path }
  }

  function moveDrag(e: PointerEvent): void {
    if (!dragStart) return
    if (!(e.buttons & 1)) {
      dragStart = null
      return
    }
    if (Math.hypot(e.clientX - dragStart.x, e.clientY - dragStart.y) < 5) return
    const path = dragStart.path
    dragStart = null
    ipc.beginDrag(path).catch((error) => toast(errorText(ipc.asMoryError(error))))
  }

  function onKey(e: KeyboardEvent): void {
    if (isEditable(e.target) && !(e.ctrlKey && e.key.toLowerCase() === 's')) return
    const item = current
    switch (actionFor(e)) {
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
    items.splice(i, 1)
    if (selected >= items.length) selected = Math.max(0, items.length - 1)
  }
</script>

<svelte:window onkeydown={onKey} onpointermove={moveDrag} onpointerup={() => (dragStart = null)} />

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
        <button class="btn ghost x" title={t('files.remove')} onclick={() => removeItem(i)}>×</button>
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
            value={current.width}
            onchange={(e) => setWidth(current, e.currentTarget.valueAsNumber)}
            onkeydown={(e) => e.key === 'Enter' && run(current)}
          />
        </label>
        <label>
          <span class="label">{t('resize.height')}</span>
          <input
            class="field"
            type="number"
            min="1"
            max={current.info.height}
            value={current.height}
            onchange={(e) => setHeight(current, e.currentTarget.valueAsNumber)}
            onkeydown={(e) => e.key === 'Enter' && run(current)}
          />
        </label>
      </div>

      <label class="check">
        <input type="checkbox" bind:checked={keepAspect} />
        {t('resize.keepAspect')}
      </label>

      <div class="row">
        <button class="btn" onclick={() => fraction(2)}>{t('resize.half')}</button>
        <button class="btn" onclick={() => fraction(4)}>{t('resize.quarter')}</button>
      </div>
      <p class="muted small">{t('resize.fractionHint')}</p>

      <label>
        <span class="label">{t('resize.filter')}</span>
        <select class="field" bind:value={filter}>
          {#each FILTERS as f (f)}
            <option value={f}>{t(`resize.filter.${f}`)}</option>
          {/each}
        </select>
      </label>

      <button class="btn primary" disabled={current.busy} onclick={() => run(current)}>{t('action.run')}</button>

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
            <button class="btn primary" onclick={() => saveItem(current)}>{t('action.save')} <kbd>Ctrl+S</kbd></button>
            <button class="btn" onclick={() => saveAs(current)}>{t('action.saveAs')}</button>
            <button class="btn" onclick={() => copy(current)}>{t('action.copy')} <kbd>Ctrl+C</kbd></button>
            <button class="btn drag-file" onpointerdown={(e) => startDrag(e, current.result!.path)}>{t('action.dragFile')}</button>
            {#if items.length > 1}
              <button class="btn" onclick={saveAll}>{t('action.saveAll')} <kbd>Ctrl+Alt+S</kbd></button>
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

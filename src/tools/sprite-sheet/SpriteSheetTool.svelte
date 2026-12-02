<!--
  Sprite Sheet (docs/tools/sprite-sheet.md): cut a sheet into frames, or
  pack frames into a sheet with a JSON atlas.

    files (left) · the sheet with the frames outlined (center) · Slice / Pack settings (right)

  Slice works on the selected file: a grid (drag it to move it) or automatic
  islands; the panel plays the frames at the chosen fps before anything is
  written. Pack takes every file in the list (GIF, WebP and video frame by
  frame). Saving a packed sheet also writes its JSON next to it.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { save } from '@tauri-apps/plugin-dialog'
  import { confirm } from '../../lib/stores/confirm.svelte'
  import { revealItemInDir } from '@tauri-apps/plugin-opener'

  import Dropdown from '../../lib/components/Dropdown.svelte'
  import AddFilesButton from '../../lib/components/AddFilesButton.svelte'
  import EmptyIntake from '../../lib/components/EmptyIntake.svelte'
  import ImageCanvas from '../../lib/components/ImageCanvas.svelte'
  import JobProgress from '../../lib/components/JobProgress.svelte'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { actionFor, isEditable, keyLabel } from '../../lib/keys'
  import { formatBytes } from '../../lib/format'
  import { evalNumber, numeric } from '../../lib/numeric'
  import { onFiles, screenGuard, takePending, toast, toastSaved } from '../../lib/stores/app.svelte'
  import type {
    FileInfo,
    JsonFormat,
    MoryError,
    PackLayout,
    PackResult,
    SliceOutput,
    SliceResult,
    SpriteRect,
  } from '../../lib/types'

  type Mode = 'slice' | 'pack'
  type GridBy = 'size' | 'count' | 'auto'

  const PREVIEW = 160 // px, the animation preview box
  const MAX_SIZES = ['1024', '2048', '4096', '8192', '16384'] as const

  let items = $state<FileInfo[]>([])
  let selected = $state(0)
  let mode = $state<Mode>('slice')
  // slice
  let gridBy = $state<GridBy>('size')
  let cellW = $state(32)
  let cellH = $state(32)
  let cols = $state(4)
  let rows = $state(4)
  let marginX = $state(0)
  let marginY = $state(0)
  let spacingX = $state(0)
  let spacingY = $state(0)
  let skipEmpty = $state(true)
  let output = $state<SliceOutput>('frames')
  let fps = $state(12)
  let rects = $state<SpriteRect[]>([])
  let sliced = $state<{ result: SliceResult; path: string; savedPath: string | null } | null>(null)
  // pack
  let layout = $state<PackLayout>('maxrects')
  let columns = $state(0)
  let trim = $state(true)
  let padding = $state(2)
  let extrude = $state(0)
  let powerOfTwo = $state(false)
  let maxSize = $state<(typeof MAX_SIZES)[number]>('4096')
  let everyNth = $state(1)
  let jsonFormat = $state<JsonFormat>('texture-packer')
  let packed = $state<{ result: PackResult; savedPath: string | null } | null>(null)
  // jobs
  let busy = $state(false)
  let cancelling = $state(false)
  let progress = $state(0)
  let jobId: string | null = null
  let error = $state<MoryError | null>(null)
  let rectsTimer: ReturnType<typeof setTimeout> | null = null
  let scale = $state(1)
  let previewCanvas = $state<HTMLCanvasElement>()
  let source: HTMLImageElement | null = null
  let gridDrag: { pointerId: number; x: number; y: number; mx: number; my: number } | null = null
  let dragStart: { x: number; y: number; path: string; pointerId: number; button: HTMLButtonElement } | null = null

  const current = $derived(items[selected])
  const animated = $derived(items.some((i) => i.kind === 'animated' || i.kind === 'video' || i.ext === 'webp'))
  const cell = $derived.by(() => {
    if (gridBy !== 'count' || !current?.width || !current.height) return { w: cellW, h: cellH }
    const w = Math.floor((current.width - marginX - spacingX * (cols - 1)) / Math.max(1, cols))
    const h = Math.floor((current.height - marginY - spacingY * (rows - 1)) / Math.max(1, rows))
    return { w: Math.max(1, w), h: Math.max(1, h) }
  })

  // ---- intake -----------------------------------------------------------------

  function add(files: FileInfo[]): void {
    for (const info of files) {
      const ok = ((info.kind === 'image' || info.kind === 'animated') && info.width !== null) || info.kind === 'video'
      if (!ok) {
        toast(t('files.unsupported', { name: info.name, ext: info.ext }))
        continue
      }
      items.push(info)
    }
    if (items.length > 0 && selected >= items.length) selected = items.length - 1
    // Several files at once are frames to pack; one is a sheet to cut.
    if (files.length > 1) mode = 'pack'
    staleAll()
  }

  onMount(() => {
    add(takePending())
    const off = onFiles(add)
    const prog = ipc.onJobProgress((p) => {
      if (p.jobId === jobId) progress = p.fraction
    })
    return () => {
      off()
      prog.then((un) => un())
      if (rectsTimer) clearTimeout(rectsTimer)
      cancel()
    }
  })

  function select(i: number): void {
    selected = i
    sliced = null
    scheduleRects()
  }

  function removeItem(i: number): void {
    if (busy) return
    items.splice(i, 1)
    if (selected >= items.length) selected = Math.max(0, items.length - 1)
    staleAll()
  }

  function staleAll(): void {
    sliced = null
    packed = null
    error = null
    scheduleRects()
  }

  // ---- slicing ----------------------------------------------------------------

  function sliceParams() {
    return {
      method: gridBy === 'auto' ? ('auto' as const) : ('grid' as const),
      cellW: cell.w,
      cellH: cell.h,
      marginX,
      marginY,
      spacingX,
      spacingY,
      skipEmpty,
      output,
      fps,
    }
  }

  function scheduleRects(): void {
    if (rectsTimer) clearTimeout(rectsTimer)
    rectsTimer = setTimeout(() => {
      rectsTimer = null
      void loadRects()
    }, 150)
  }

  async function loadRects(): Promise<void> {
    const item = current
    if (!item || item.kind === 'video' || mode !== 'slice') {
      rects = []
      return
    }
    try {
      const list = await ipc.spriteSliceRects(item.path, sliceParams())
      if (current === item) rects = list
    } catch (e) {
      rects = []
      error = ipc.asMoryError(e)
    }
  }

  function sliceChanged(): void {
    sliced = null
    error = null
    scheduleRects()
  }

  /** A number field: arithmetic allowed, clamped to `min`. */
  function setNumber(e: Event, min: number, apply: (v: number) => void): void {
    const v = evalNumber((e.currentTarget as HTMLInputElement).value)
    if (Number.isFinite(v)) apply(Math.max(min, Math.round(v)))
  }

  // The grid moves with the mouse: the drag changes the offset.
  function gridDown(e: PointerEvent): void {
    if (gridBy === 'auto' || e.button !== 0) return
    try {
      ;(e.currentTarget as Element).setPointerCapture(e.pointerId)
    } catch {
      // A pointer that is already gone: the drag still follows the moves.
    }
    gridDrag = { pointerId: e.pointerId, x: e.clientX, y: e.clientY, mx: marginX, my: marginY }
  }

  function gridMove(e: PointerEvent): void {
    if (!gridDrag || e.pointerId !== gridDrag.pointerId) return
    marginX = Math.max(0, Math.round(gridDrag.mx + (e.clientX - gridDrag.x) / scale))
    marginY = Math.max(0, Math.round(gridDrag.my + (e.clientY - gridDrag.y) / scale))
    sliceChanged()
  }

  function gridUp(e: PointerEvent): void {
    if (gridDrag?.pointerId === e.pointerId) gridDrag = null
  }

  // The frames played in the panel, straight from the picture.
  $effect(() => {
    const path = mode === 'slice' ? current?.path : undefined
    source = null
    if (!path || current?.kind === 'video') return
    const img = new Image()
    img.src = ipc.fileUrl(path)
    img.decode().then(() => {
      if (current?.path === path) source = img
    }, () => {})
  })

  $effect(() => {
    const list = rects
    const ctx = previewCanvas?.getContext('2d')
    const delay = 1000 / Math.max(0.5, fps)
    if (!ctx || list.length === 0) return
    const fw = Math.max(...list.map((r) => r.w))
    const fh = Math.max(...list.map((r) => r.h))
    const k = Math.min(PREVIEW / fw, PREVIEW / fh)
    ctx.imageSmoothingEnabled = k < 1
    let i = 0
    const timer = setInterval(() => {
      if (!source) return
      const r = list[i % list.length]!
      ctx.clearRect(0, 0, PREVIEW, PREVIEW)
      // Centred, standing on the bottom edge, as in the GIF / WebP.
      const w = r.w * k
      const h = r.h * k
      ctx.drawImage(source, r.x, r.y, r.w, r.h, (PREVIEW - w) / 2, (PREVIEW + fh * k) / 2 - h, w, h)
      i++
    }, delay)
    return () => clearInterval(timer)
  })

  // ---- running ----------------------------------------------------------------

  async function run(): Promise<void> {
    if (busy || !current) return
    busy = true
    cancelling = false
    progress = 0
    error = null
    const id = ipc.newJobId('sprite-sheet')
    jobId = id
    try {
      if (mode === 'slice') {
        const result = await ipc.spriteSlice(id, current.path, sliceParams())
        sliced = { result, path: current.path, savedPath: null }
      } else {
        const result = await ipc.spritePack(id, items.map((i) => i.path), {
          layout,
          columns: columns > 0 ? columns : null,
          trim,
          padding,
          extrude,
          powerOfTwo,
          maxSize: Number(maxSize),
          everyNth,
        })
        packed = { result, savedPath: null }
      }
    } catch (e) {
      const err = ipc.asMoryError(e)
      if (err.code === 'packMissing') toast(t('sprite.needsFfmpeg'))
      error = cancelling ? { code: 'cancelled', message: 'cancelled' } : err
    } finally {
      busy = false
      cancelling = false
      jobId = null
    }
  }

  function cancel(): void {
    if (!jobId || cancelling) return
    cancelling = true
    void ipc.cancelJob(jobId)
  }

  // ---- saving ---------------------------------------------------------------------

  function resultPath(): string | null {
    return mode === 'slice' ? (sliced?.result.path ?? null) : (packed?.result.path ?? null)
  }

  /** The packed sheet's JSON goes next to wherever the PNG went. */
  async function afterSave(path: string): Promise<void> {
    if (mode === 'slice' && sliced) sliced.savedPath = path
    if (mode === 'pack' && packed) {
      packed.savedPath = path
      try {
        const json = await ipc.spriteWriteJson(path, packed.result.atlas, jsonFormat)
        toast(t('sprite.savedWithJson', { path, json }))
        return
      } catch (e) {
        toast(errorText(ipc.asMoryError(e)))
      }
    }
    toastSaved(path)
  }

  async function saveResult(): Promise<void> {
    const staged = resultPath()
    if (!staged || busy || !current) return
    const r = mode === 'slice' ? sliced!.result : packed!.result
    const args = { staged, source: current.path, tool: 'sprite-sheet' as const, width: r.width, height: r.height, overwrite: false }
    try {
      let outcome = await ipc.saveResult(args)
      if (outcome.kind === 'exists') {
        const yes = await confirm(t('result.exists', { path: outcome.path }), { kind: 'warning', okLabel: t('action.overwrite') })
        if (!yes) return
        outcome = await ipc.saveResult({ ...args, overwrite: true })
      }
      await afterSave(outcome.path)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function saveAs(): Promise<void> {
    const staged = resultPath()
    if (!staged || busy || !current) return
    const ext = staged.split('.').pop() ?? 'png'
    const stem = current.name.replace(/\.[^.]+$/, '')
    const dest = await save({ defaultPath: `${stem}${mode === 'pack' ? '_sheet' : ''}.${ext}`, filters: [{ name: ext.toUpperCase(), extensions: [ext] }] })
    if (!dest) return
    try {
      await afterSave(await ipc.saveResultTo(staged, dest))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function copy(): Promise<void> {
    const staged = resultPath()
    if (!staged || busy) return
    try {
      await ipc.copyImageToClipboard(staged)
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
    ipc.beginDrag(path).catch((err) => toast(errorText(ipc.asMoryError(err))))
  }

  /** Hidden tools stay mounted (D-053): keys belong to the one on screen. */
  const onScreen = screenGuard()

  function onKey(e: KeyboardEvent): void {
    if (!onScreen()) return
    if (e.defaultPrevented || isEditable(e.target)) return
    const action = actionFor(e)
    if (action === 'back' && busy) {
      cancel()
      e.preventDefault()
      e.stopPropagation()
      return
    }
    if (e.key === 'Enter' && !e.ctrlKey && !e.altKey) {
      void run()
      e.preventDefault()
      return
    }
    if (action === 'save') void saveResult()
    else if (action === 'saveAs') void saveAs()
    else if (action === 'copy') void copy()
    else return
    e.preventDefault()
  }

  function setMode(m: Mode): void {
    mode = m
    error = null
    scheduleRects()
  }
</script>

<svelte:window onkeydowncapture={onKey} onpointermove={moveDrag} onpointerup={(e) => stopDrag(e.pointerId)} onpointercancel={(e) => stopDrag(e.pointerId)} />

{#snippet number(label: string, value: number, min: number, apply: (v: number) => void, onchange: () => void)}
  <label class="num">
    <span class="small">{label}</span>
    <input class="field" type="text" inputmode="numeric" use:numeric {min} value={value}
      onchange={(e) => { setNumber(e, min, apply); onchange() }} />
  </label>
{/snippet}

{#snippet resultActions(path: string, savedPath: string | null)}
  <div class="actions">
    <button class="btn primary" disabled={busy} onclick={saveResult} title={keyLabel('Ctrl+S')}>{t('action.save')}</button>
    <button class="btn" disabled={busy} onclick={saveAs}>{t('action.saveAs')}</button>
    <button class="btn" disabled={busy} onclick={copy} title={keyLabel('Ctrl+C')}>{t('action.copy')}</button>
    <button class="btn drag-file" disabled={busy} onpointerdown={(e) => startDrag(e, path)} onlostpointercapture={(e) => stopDrag(e.pointerId)}>{t('action.dragFile')}</button>
    {#if savedPath}
      <button class="btn" onclick={() => showInFolder(savedPath)}>{t('action.showInFolder')}</button>
    {/if}
  </div>
{/snippet}

<div class="tool">
  <!-- files -->
  <aside class="files well beam-r">
    {#each items as item, i (item.path + i)}
      <div class="file" class:active={i === selected}>
        <button class="pick" onclick={() => select(i)}>
          {#if item.kind === 'video'}
            <span class="thumb">{item.ext.toUpperCase()}</span>
          {:else}
            <img src={ipc.fileUrl(item.path)} alt="" />
          {/if}
          <span class="meta">
            <span class="fname">{item.name}</span>
            <span class="small muted">{item.width ? `${item.width} × ${item.height}` : item.ext.toUpperCase()}</span>
          </span>
        </button>
        <button class="btn ghost x" title={t('files.remove')} disabled={busy} onclick={() => removeItem(i)}>×</button>
      </div>
    {/each}
    {#if items.length > 0}<AddFilesButton />{/if}
  </aside>

  <!-- sheet -->
  <main class="stage well">
    {#if !current}
      <div class="empty"><EmptyIntake /></div>
    {:else if mode === 'pack' && packed}
      {#key packed.result.path}
        <ImageCanvas bind:scale path={packed.result.path} width={packed.result.atlas.width} height={packed.result.atlas.height} pixelated>
          <svg class="overlay" viewBox="0 0 {packed.result.atlas.width} {packed.result.atlas.height}" style:--line="{1 / scale}px" role="presentation">
            {#each packed.result.atlas.frames as f (f.name)}
              <rect class="frame" x={f.frame.x} y={f.frame.y} width={f.frame.w} height={f.frame.h} />
            {/each}
          </svg>
        </ImageCanvas>
      {/key}
    {:else if mode === 'pack'}
      <div class="empty"><p class="muted">{t('sprite.packHint', { n: items.length })}</p></div>
    {:else if current.kind === 'video'}
      <div class="empty"><p class="muted">{t('sprite.videoPackOnly')}</p></div>
    {:else}
      {#key current.path}
        <ImageCanvas bind:scale path={current.path} width={current.width ?? 1} height={current.height ?? 1} pixelated>
          <svg
            class="overlay"
            class:movable={gridBy !== 'auto'}
            viewBox="0 0 {current.width} {current.height}"
            style:--line="{1 / scale}px"
            role="presentation"
            onpointerdown={gridDown}
            onpointermove={gridMove}
            onpointerup={gridUp}
            onpointercancel={gridUp}
          >
            {#each rects as r, i (i)}
              <rect class="frame" x={r.x} y={r.y} width={r.w} height={r.h} />
            {/each}
          </svg>
        </ImageCanvas>
      {/key}
    {/if}
  </main>

  <!-- settings -->
  <aside class="panel plate rusted beam-l">
    <div class="tabs" role="tablist">
      <button class="btn" class:primary={mode === 'slice'} role="tab" aria-selected={mode === 'slice'} onclick={() => setMode('slice')}>{t('sprite.mode.slice')}</button>
      <button class="btn" class:primary={mode === 'pack'} role="tab" aria-selected={mode === 'pack'} onclick={() => setMode('pack')}>{t('sprite.mode.pack')}</button>
    </div>

    {#if mode === 'slice'}
      <Dropdown
        label={t('sprite.method')}
        value={gridBy}
        options={[
          { value: 'size', label: t('sprite.gridBy.size') },
          { value: 'count', label: t('sprite.gridBy.count') },
          { value: 'auto', label: t('sprite.gridBy.auto') },
        ]}
        onChange={(v) => { gridBy = v; sliceChanged() }}
      />
      {#if gridBy === 'size'}
        <div class="row">
          {@render number(t('sprite.cellW'), cellW, 1, (v) => (cellW = v), sliceChanged)}
          {@render number(t('sprite.cellH'), cellH, 1, (v) => (cellH = v), sliceChanged)}
        </div>
      {:else if gridBy === 'count'}
        <div class="row">
          {@render number(t('sprite.cols'), cols, 1, (v) => (cols = v), sliceChanged)}
          {@render number(t('sprite.rows'), rows, 1, (v) => (rows = v), sliceChanged)}
        </div>
        <p class="small muted">{t('sprite.cellIs', { w: cell.w, h: cell.h })}</p>
      {/if}
      {#if gridBy !== 'auto'}
        <div class="row">
          {@render number(t('sprite.marginX'), marginX, 0, (v) => (marginX = v), sliceChanged)}
          {@render number(t('sprite.marginY'), marginY, 0, (v) => (marginY = v), sliceChanged)}
        </div>
        <div class="row">
          {@render number(t('sprite.spacingX'), spacingX, 0, (v) => (spacingX = v), sliceChanged)}
          {@render number(t('sprite.spacingY'), spacingY, 0, (v) => (spacingY = v), sliceChanged)}
        </div>
        <label class="check"><input type="checkbox" bind:checked={skipEmpty} onchange={sliceChanged} /> {t('sprite.skipEmpty')}</label>
        <p class="small muted">{t('sprite.dragGrid')}</p>
      {:else}
        <p class="small muted">{t('sprite.autoTip')}</p>
      {/if}

      <p class="small">{t('sprite.frames', { n: rects.length })}</p>
      {#if rects.length > 0}
        <div class="preview-row">
          <canvas class="preview" bind:this={previewCanvas} width={PREVIEW} height={PREVIEW}></canvas>
          {@render number(t('sprite.fps'), fps, 1, (v) => (fps = Math.min(120, v)), () => (sliced = null))}
        </div>
      {/if}

      <Dropdown
        label={t('sprite.output')}
        value={output}
        options={[
          { value: 'frames', label: t('sprite.output.frames') },
          { value: 'gif', label: t('sprite.output.gif') },
          { value: 'webp', label: t('sprite.output.webp') },
        ]}
        onChange={(v) => { output = v; sliced = null }}
      />
      <button class="btn primary" disabled={busy || rects.length === 0 || current?.kind === 'video'} onclick={run} title="Enter">{t('sprite.slice')}</button>
    {:else}
      <Dropdown
        label={t('sprite.layout')}
        value={layout}
        options={[
          { value: 'maxrects', label: t('sprite.layout.maxrects') },
          { value: 'grid', label: t('sprite.layout.grid') },
        ]}
        onChange={(v) => { layout = v; packed = null }}
      />
      <div class="row">
        {#if layout === 'grid'}
          {@render number(t('sprite.columns'), columns, 0, (v) => (columns = v), () => (packed = null))}
        {/if}
        {@render number(t('sprite.padding'), padding, 0, (v) => (padding = v), () => (packed = null))}
        {@render number(t('sprite.extrude'), extrude, 0, (v) => (extrude = Math.min(4, v)), () => (packed = null))}
      </div>
      <label class="check"><input type="checkbox" bind:checked={trim} onchange={() => (packed = null)} /> {t('sprite.trim')}</label>
      <label class="check"><input type="checkbox" bind:checked={powerOfTwo} onchange={() => (packed = null)} /> {t('sprite.pot')}</label>
      <div class="field-row">
        <span class="small">{t('sprite.maxSize')}</span>
        <Dropdown label={t('sprite.maxSize')} value={maxSize} options={MAX_SIZES.map((s) => ({ value: s, label: `${s} px` }))} onChange={(v) => { maxSize = v; packed = null }} />
      </div>
      {#if animated}
        {@render number(t('sprite.everyNth'), everyNth, 1, (v) => (everyNth = v), () => (packed = null))}
      {/if}
      <div class="field-row">
        <span class="small">{t('sprite.json')}</span>
        <Dropdown
          label={t('sprite.json')}
          value={jsonFormat}
          options={[
            { value: 'texture-packer', label: t('sprite.json.texture-packer') },
            { value: 'simple', label: t('sprite.json.simple') },
          ]}
          onChange={(v) => (jsonFormat = v)}
        />
      </div>
      <button class="btn primary" disabled={busy || items.length === 0} onclick={run} title="Enter">{t('sprite.pack', { n: items.length })}</button>
    {/if}

    {#if busy}
      <JobProgress fileName={current?.name ?? ''} label={mode === 'slice' ? undefined : t('sprite.packing')} fraction={progress} {cancelling} onCancel={cancel} />
    {/if}
    {#if error}
      <p class="small error-text">{errorText(error)}</p>
    {/if}

    {#if mode === 'slice' && sliced}
      <div class="result">
        <span>{t('sprite.sliced', { n: sliced.result.frames, size: formatBytes(sliced.result.bytes) })}</span>
        {#if output !== 'frames'}
          <img class="anim" src={ipc.fileUrl(sliced.result.path)} alt="" />
        {/if}
        {@render resultActions(sliced.result.path, sliced.savedPath)}
      </div>
    {:else if mode === 'pack' && packed}
      <div class="result">
        <span>{t('sprite.packed', { n: packed.result.atlas.frames.length, w: packed.result.atlas.width, h: packed.result.atlas.height, size: formatBytes(packed.result.bytes) })}</span>
        {@render resultActions(packed.result.path, packed.savedPath)}
      </div>
    {/if}
  </aside>
</div>

<style>
  .tool {
    display: grid;
    grid-template-columns: 220px 1fr 300px;
    height: 100%;
    min-height: 0;
  }

  .files {
    overflow: auto;
    padding: 6px;
  }

  .file {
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
    object-fit: contain;
    background: var(--well-0);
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

  .fname {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--fs-sm);
  }

  .x {
    height: 26px;
    padding: 0 8px;
  }

  .stage {
    position: relative;
    min-width: 0;
    min-height: 0;
  }

  .empty {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    padding: 24px;
    text-align: center;
  }

  .overlay {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }

  .overlay.movable {
    cursor: move;
  }

  .frame {
    fill: none;
    stroke: var(--accent);
    stroke-width: var(--line);
  }

  .panel {
    display: flex;
    flex-direction: column;
    gap: 12px;
    overflow: auto;
    /* clear of the rust that creeps in from the plate's edge */
    padding: 24px 20px 20px;
  }

  .panel > :global(*) {
    flex-shrink: 0;
  }

  .tabs {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 6px;
  }

  .row {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(70px, 1fr));
    gap: 8px;
  }

  .num,
  .field-row {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .num input {
    width: 100%;
  }

  label.check {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .preview-row {
    display: flex;
    align-items: flex-end;
    gap: 12px;
  }

  .preview {
    width: 160px;
    height: 160px;
    box-shadow: var(--sunken);
    background: var(--well-0);
    image-rendering: pixelated;
  }

  .anim {
    max-width: 100%;
    max-height: 160px;
    align-self: flex-start;
    image-rendering: pixelated;
    background: var(--well-0);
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

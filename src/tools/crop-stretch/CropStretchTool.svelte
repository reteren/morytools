<!--
  Crop & Stretch for images, GIF and animated WebP (docs/tools/crop-stretch.md).

    file queue (left) · canvas with the crop frame + timeline (center) · fields + actions (right)

  No batch crop (Q9): files go one by one, "Next file" moves down the queue.
  Every frame / time / speed change goes through History, so Ctrl+Z / Ctrl+Y
  undo each action.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { ask, save } from '@tauri-apps/plugin-dialog'
  import { revealItemInDir } from '@tauri-apps/plugin-opener'

  import AnimationTimeline from '../../lib/components/AnimationTimeline.svelte'
  import ImageCanvas from '../../lib/components/ImageCanvas.svelte'
  import JobProgress from '../../lib/components/JobProgress.svelte'
  import { History } from '../../lib/history'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { actionFor, isEditable } from '../../lib/keys'
  import { formatBytes, formatDelta } from '../../lib/format'
  import { app, onFiles, takePending, toast } from '../../lib/stores/app.svelte'
  import type { AnimationInfo, CropRect, FileInfo, MoryError, StagedResult } from '../../lib/types'
  import {
    HANDLES,
    RATIO_PRESETS,
    clampRect,
    dragHandle,
    drawRect,
    fitRatio,
    fullRect,
    isFull,
    moveRect,
    ratioOf,
    sameRect,
    type Handle,
    type RatioPreset,
    type Size,
  } from './geometry'

  interface Edit {
    rect: CropRect
    startMs: number | null
    endMs: number | null
    speed: number
  }

  interface Item extends Edit {
    info: FileInfo
    size: Size
    animation: AnimationInfo | null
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
  let preset = $state<RatioPreset>('free')
  let scale = $state(1)
  let canvas = $state<ImageCanvas>()
  let draft = $state<CropRect | null>(null)
  let gesture: {
    pointerId: number
    target: Element
    kind: 'move' | 'draw' | Handle
    origin: { x: number; y: number }
    from: CropRect
  } | null = null
  let dragStart: { x: number; y: number; path: string; pointerId: number; button: HTMLButtonElement } | null = null
  const cancelledJobIds = new Set<string>()
  const history = new History()

  const current = $derived(items[selected])
  const busy = $derived(items.some((item) => item.busy))
  const shownRect = $derived(draft ?? current?.rect)
  const handleSize = $derived(10 / scale)

  // ---- intake -----------------------------------------------------------------

  async function add(files: FileInfo[]): Promise<void> {
    for (const info of files) {
      if ((info.kind !== 'image' && info.kind !== 'animated') || info.width === null || info.height === null) {
        toast(t('files.unsupported', { name: info.name, ext: info.ext }))
        continue
      }
      let animation: AnimationInfo | null = null
      try {
        animation = await ipc.probeAnimation(info.path)
      } catch (e) {
        toast(errorText(ipc.asMoryError(e)))
        continue
      }
      const size = { width: animation?.width ?? info.width, height: animation?.height ?? info.height }
      items.push({
        info,
        size,
        animation,
        rect: fullRect(size),
        startMs: null,
        endMs: null,
        speed: 1,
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
    void add(takePending())
    const offFiles = onFiles((files) => void add(files))
    const progress = ipc.onJobProgress((p) => {
      const item = items.find((i) => i.jobId === p.jobId)
      if (item) item.progress = p.fraction
    })
    return () => {
      cancelJob()
      stopDrag()
      offFiles()
      progress.then((un) => un())
    }
  })

  // ---- edits (all undoable) -----------------------------------------------------

  function change(item: Item, patch: Partial<Edit>): void {
    const next: Edit = { rect: item.rect, startMs: item.startMs, endMs: item.endMs, speed: item.speed, ...patch }
    if (
      sameRect(next.rect, item.rect) &&
      next.startMs === item.startMs &&
      next.endMs === item.endMs &&
      next.speed === item.speed
    ) {
      return
    }
    const before = {
      rect: item.rect,
      startMs: item.startMs,
      endMs: item.endMs,
      speed: item.speed,
      result: item.result,
      savedPath: item.savedPath,
      error: item.error,
    }
    history.execute({
      do: () => {
        Object.assign(item, next)
        item.result = null
        item.savedPath = null
        item.error = null
      },
      undo: () => Object.assign(item, before),
    })
  }

  function setRect(item: Item, rect: CropRect): void {
    change(item, { rect: clampRect(rect, item.size) })
  }

  function setField(item: Item, field: keyof CropRect, value: number): void {
    if (!Number.isFinite(value)) return
    const rect = { ...item.rect, [field]: value }
    const ratio = ratioOf(preset, item.size)
    if (ratio !== null && field === 'width') rect.height = value / ratio
    if (ratio !== null && field === 'height') rect.width = value * ratio
    setRect(item, rect)
  }

  function choosePreset(next: RatioPreset): void {
    if (next === preset) return
    const previous = preset
    history.execute({ do: () => (preset = next), undo: () => (preset = previous) })
    if (current) setRect(current, fitRatio(current.rect, ratioOf(next, current.size), current.size))
  }

  function selectAll(item: Item): void {
    setRect(item, fitRatio(fullRect(item.size), ratioOf(preset, item.size), item.size))
  }

  async function trim(item: Item): Promise<void> {
    try {
      const bounds = await ipc.trimTransparentBounds(item.info.path)
      if (bounds) setRect(item, bounds)
      else toast(t('crop.nothingToTrim'))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  // ---- frame gestures ------------------------------------------------------------

  function imagePoint(e: PointerEvent): { x: number; y: number } {
    return canvas?.clientToImage(e.clientX, e.clientY) ?? { x: 0, y: 0 }
  }

  function beginGesture(e: PointerEvent, kind: 'move' | 'draw' | Handle): void {
    if (e.button !== 0 || !current || busy) return
    e.preventDefault()
    e.stopPropagation()
    canvas?.focus()
    const target = e.currentTarget as Element
    target.setPointerCapture(e.pointerId)
    gesture = { pointerId: e.pointerId, target, kind, origin: imagePoint(e), from: current.rect }
    draft = current.rect
  }

  function moveGesture(e: PointerEvent): void {
    if (!gesture || e.pointerId !== gesture.pointerId || !current) return
    const point = imagePoint(e)
    const dx = point.x - gesture.origin.x
    const dy = point.y - gesture.origin.y
    const { from } = gesture
    // Shift keeps the frame's own proportion when no preset is chosen.
    const ratio = ratioOf(preset, current.size) ?? (e.shiftKey ? from.width / from.height : null)
    if (gesture.kind === 'move') draft = moveRect(from, dx, dy, current.size)
    else if (gesture.kind === 'draw') draft = drawRect(gesture.origin, point, current.size, ratio, e.altKey)
    else draft = dragHandle(from, gesture.kind, dx, dy, current.size, ratio, e.altKey)
  }

  function endGesture(e: PointerEvent): void {
    if (!gesture || e.pointerId !== gesture.pointerId) return
    const { target, pointerId } = gesture
    gesture = null
    if (target.hasPointerCapture(pointerId)) target.releasePointerCapture(pointerId)
    const rect = draft
    draft = null
    if (current && rect) setRect(current, rect)
  }

  function onCanvasKey(e: KeyboardEvent): void {
    const item = current
    if (!item || busy) return
    const ctrl = e.ctrlKey || e.metaKey
    const step = e.shiftKey ? 10 : 1
    const moves: Record<string, [number, number]> = {
      ArrowLeft: [-step, 0],
      ArrowRight: [step, 0],
      ArrowUp: [0, -step],
      ArrowDown: [0, step],
    }
    const move = moves[e.key]
    if (e.key.toLowerCase() === 'a' && !e.altKey) selectAll(item)
    else if (move && !ctrl) setRect(item, moveRect(item.rect, move[0], move[1], item.size))
    else if (e.key === 'Enter') void run(item)
    else if (e.key === 'Escape') setRect(item, fullRect(item.size))
    else return
    // Keep A / Esc away from the page-level shortcuts (Esc = back).
    e.preventDefault()
    e.stopPropagation()
  }

  // ---- running ----------------------------------------------------------------

  async function run(item: Item): Promise<void> {
    if (busy) return
    item.busy = true
    item.cancelling = false
    item.error = null
    item.savedPath = null
    item.progress = 0
    const jobId = ipc.newJobId('crop-stretch')
    item.jobId = jobId
    try {
      const animated = item.animation !== null
      const result = await ipc.cropStretch(jobId, item.info.path, {
        crop: isFull(item.rect, item.size) ? null : item.rect,
        startMs: animated ? item.startMs : null,
        endMs: animated ? item.endMs : null,
        speed: animated ? item.speed : 1,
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

  function cancelJob(): void {
    for (const item of items) {
      if (!item.busy || !item.jobId || item.cancelling) continue
      item.cancelling = true
      cancelledJobIds.add(item.jobId)
      ipc.cancelJob(item.jobId).catch((error) => toast(errorText(ipc.asMoryError(error))))
    }
  }

  function next(): void {
    if (selected < items.length - 1) selected += 1
  }

  // ---- saving (same flow as Resize) -------------------------------------------------

  function isCurrentResult(item: Item, result: StagedResult): boolean {
    return items.includes(item) && !item.busy && item.result === result
  }

  async function saveItem(item: Item, quiet = false): Promise<string | null> {
    if (!item.result || item.busy) return null
    const result = item.result
    const args = {
      staged: result.path,
      source: item.info.path,
      tool: 'crop-stretch' as const,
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
    const dest = await save({ defaultPath: item.info.name, filters: [{ name: ext.toUpperCase(), extensions: [ext] }] })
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
      cancelJob()
      e.preventDefault()
      e.stopPropagation()
      return
    }
    const item = current
    switch (action) {
      case 'undo':
        if (!busy) history.undo()
        break
      case 'redo':
        if (!busy) history.redo()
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
    if (busy) return
    items.splice(i, 1)
    history.clear()
    if (selected >= items.length) selected = Math.max(0, items.length - 1)
  }
</script>

<svelte:window onkeydowncapture={onKey} onpointermove={moveDrag} onpointerup={(e) => stopDrag(e.pointerId)} onpointercancel={(e) => stopDrag(e.pointerId)} />

<div class="tool">
  <!-- queue -->
  <aside class="files">
    {#each items as item, i (item.info.path + i)}
      <div class="file" class:active={i === selected}>
        <button class="pick" disabled={busy} onclick={() => (selected = i)}>
          <img src={ipc.fileUrl(item.result?.path ?? item.info.path)} alt="" />
          <span class="fname">{item.info.name}</span>
          {#if item.busy}<span class="bar" style="--p: {item.progress * 100}%"></span>{/if}
        </button>
        <button class="btn ghost x" title={t('files.remove')} disabled={busy} onclick={() => removeItem(i)}>×</button>
      </div>
    {/each}
  </aside>

  <!-- canvas + timeline -->
  <main class="stage">
    {#if !current || !shownRect}
      <p class="empty muted">{t('files.empty')}</p>
    {:else}
      <div class="canvas">
        {#key current.info.path}
          <ImageCanvas
            bind:this={canvas}
            bind:scale
            padding={24}
            path={current.info.path}
            width={current.size.width}
            height={current.size.height}
            onCanvasKeydown={onCanvasKey}
          >
            <!-- svelte-ignore a11y_no_static_element_interactions -->
            <div
              class="overlay"
              onpointerdown={(e) => beginGesture(e, 'draw')}
              onpointermove={moveGesture}
              onpointerup={endGesture}
              onpointercancel={endGesture}
            >
              <div
                class="frame"
                style:left="{shownRect.x}px"
                style:top="{shownRect.y}px"
                style:width="{shownRect.width}px"
                style:height="{shownRect.height}px"
                style:--line="{1 / scale}px"
                onpointerdown={(e) => beginGesture(e, 'move')}
                onpointermove={moveGesture}
                onpointerup={endGesture}
                onpointercancel={endGesture}
              >
                {#if draft}
                  <div class="thirds"></div>
                {/if}
                {#each HANDLES as handle (handle)}
                  <span
                    class="handle {handle}"
                    style:width="{handleSize}px"
                    style:height="{handleSize}px"
                    onpointerdown={(e) => beginGesture(e, handle)}
                    onpointermove={moveGesture}
                    onpointerup={endGesture}
                    onpointercancel={endGesture}
                  ></span>
                {/each}
              </div>
            </div>
          </ImageCanvas>
        {/key}
      </div>
      {#if current.animation}
        <AnimationTimeline
          info={current.animation}
          startMs={current.startMs}
          endMs={current.endMs}
          speed={current.speed}
          onTrim={(startMs, endMs) => change(current, { startMs, endMs })}
          onSpeed={(speed) => change(current, { speed })}
        />
      {/if}
    {/if}
  </main>

  <!-- parameters -->
  <aside class="panel">
    {#if current}
      <p class="muted small">{t('resize.original', { w: current.size.width, h: current.size.height })}</p>

      <div class="row">
        {#each ['x', 'y', 'width', 'height'] as const as field (field)}
          <label>
            <span class="label">{t(`crop.${field}`)}</span>
            <input
              class="field"
              type="number"
              min={field === 'width' || field === 'height' ? 1 : 0}
              disabled={busy}
              value={current.rect[field]}
              onchange={(e) => {
                setField(current, field, e.currentTarget.valueAsNumber)
                e.currentTarget.value = String(current.rect[field])
              }}
            />
          </label>
        {/each}
      </div>

      <label>
        <span class="label">{t('crop.ratio')}</span>
        <select class="field" value={preset} disabled={busy} onchange={(e) => choosePreset(e.currentTarget.value as RatioPreset)}>
          {#each RATIO_PRESETS as p (p)}
            <option value={p}>{t(`crop.ratio.${p}`)}</option>
          {/each}
        </select>
      </label>

      <div class="row">
        <button class="btn" disabled={busy} onclick={() => selectAll(current)}>{t('crop.selectAll')} <kbd>A</kbd></button>
        <button class="btn" disabled={busy} onclick={() => trim(current)}>{t('crop.trim')}</button>
      </div>
      <p class="muted small">{t('crop.hint')}</p>

      <button class="btn primary" disabled={busy} onclick={() => run(current)}>{t('action.run')} <kbd>Enter</kbd></button>

      {#if current.busy}
        <JobProgress fileName={current.info.name} fraction={current.progress} cancelling={current.cancelling} onCancel={cancelJob} />
      {/if}

      {#if current.error}
        <p class="error-text small">{errorText(current.error)}</p>
      {/if}

      {#if current.result}
        <div class="result">
          <img class="thumb" src={ipc.fileUrl(current.result.path)} alt="" />
          <span>
            {t('result.size', { w: current.result.width ?? 0, h: current.result.height ?? 0, size: formatBytes(current.result.bytes) })}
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
              <button class="btn" disabled={busy} onclick={saveAll}>{t('action.saveAll')} <kbd>Ctrl+Alt+S</kbd></button>
            {/if}
          </div>
        </div>
      {/if}

      {#if selected < items.length - 1}
        <button class="btn" disabled={busy} onclick={next}>{t('crop.nextFile')}</button>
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

  .stage {
    display: grid;
    grid-template-rows: 1fr auto;
    min-width: 0;
    min-height: 0;
  }

  .canvas {
    min-height: 0;
  }

  .empty {
    align-self: center;
    justify-self: center;
    max-width: 280px;
    text-align: center;
  }

  .overlay {
    position: absolute;
    inset: 0;
    cursor: crosshair;
  }

  .frame {
    position: absolute;
    box-sizing: border-box;
    /* The frame lives in image pixels under the zoom transform; a border would
       be rounded up to one image pixel, an inset shadow stays one screen pixel.
       The outer shadow dims everything outside the frame. */
    box-shadow:
      inset 0 0 0 var(--line) var(--accent),
      0 0 0 100000px var(--scrim-1);
    cursor: move;
  }

  .thirds {
    position: absolute;
    inset: 0;
    pointer-events: none;
    background-image:
      linear-gradient(to right, transparent calc(100% / 3 - var(--line) / 2), var(--accent) 0, var(--accent) calc(100% / 3 + var(--line) / 2), transparent 0, transparent calc(200% / 3 - var(--line) / 2), var(--accent) 0, var(--accent) calc(200% / 3 + var(--line) / 2), transparent 0),
      linear-gradient(to bottom, transparent calc(100% / 3 - var(--line) / 2), var(--accent) 0, var(--accent) calc(100% / 3 + var(--line) / 2), transparent 0, transparent calc(200% / 3 - var(--line) / 2), var(--accent) 0, var(--accent) calc(200% / 3 + var(--line) / 2), transparent 0);
    opacity: 0.6;
  }

  .handle {
    position: absolute;
    box-sizing: border-box;
    background: var(--accent);
    transform: translate(-50%, -50%);
  }

  .handle.nw { left: 0; top: 0; cursor: nwse-resize; }
  .handle.n { left: 50%; top: 0; cursor: ns-resize; }
  .handle.ne { left: 100%; top: 0; cursor: nesw-resize; }
  .handle.e { left: 100%; top: 50%; cursor: ew-resize; }
  .handle.se { left: 100%; top: 100%; cursor: nwse-resize; }
  .handle.s { left: 50%; top: 100%; cursor: ns-resize; }
  .handle.sw { left: 0; top: 100%; cursor: nesw-resize; }
  .handle.w { left: 0; top: 50%; cursor: ew-resize; }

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

  .thumb {
    max-width: 100%;
    max-height: 160px;
    object-fit: contain;
    align-self: center;
  }

  .actions {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .drag-file { cursor: grab; }
</style>

<!--
  Remove background (docs/tools/remove-background.md): the model makes a mask,
  the pixels stay the original's.

    file list (left) · zoomable before/after with the brush (center) · options (right)

  BiRefNet makes the mask once per file (seconds; the first run also loads the
  model), every other change only re-renders over it. The brush has a model of
  its own (SAM 2, D-106): while a stroke is drawn, the thing it will take is
  shown as a tint; when it is done a small preview comes first and the whole
  picture is rendered once the brush rests, or when it is saved. Needs the
  onnxruntime and birefnet packs; the brush also sam2.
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
  import PackBundle from '../../lib/components/PackBundle.svelte'
  import PackGate from '../../lib/components/PackGate.svelte'
  import { Batch, batchPrefs, type Outcome } from '../../lib/batch.svelte'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { actionFor, isEditable, keyLabel } from '../../lib/keys'
  import { formatBytes } from '../../lib/format'
  import { app, onFiles, screenGuard, takePending, toast, toastSaved } from '../../lib/stores/app.svelte'
  import type { FileInfo, MoryError, NobgMask, NobgParams, NobgStroke, StagedResult } from '../../lib/types'

  interface Item {
    info: FileInfo
    mask: NobgMask | null
    result: StagedResult | null
    /** Newer than `result`: shown instead of it until the whole is rendered. */
    preview: string | null
    /** `result` lacks something; the whole picture is rendered again before it is used. */
    stale: boolean
    /** The run going on, for whoever has to wait for it. */
    pending: Promise<void> | null
    /** The strokes `result` was rendered with (same objects as in `strokes`). */
    rendered: NobgStroke[]
    strokes: NobgStroke[]
    redo: NobgStroke[]
    savedPath: string | null
    error: MoryError | null
    stage: 'mask' | 'preview' | 'render' | null
    cancelling: boolean
    jobId: string | null
    progress: number
    /** Bumped by every render request; older answers are dropped. */
    gen: number
  }

  type Brush = 'pan' | 'keep' | 'remove'

  const PACKS = ['onnxruntime', 'birefnet'] as const
  /** Longest side of the brush preview layer; strokes are kept in source pixels. */
  const PAINT_MAX = 2048
  /** Pictures up to this many pixels are rendered whole at once. */
  const WHOLE_PIXELS = 2_500_000
  /** The brush rests this long before the whole picture is rendered (ms). */
  const REST = 600

  let items = $state<Item[]>([])
  let selected = $state(0)
  let ready = $state<boolean | null>(null)
  /** The brush's own pack is there. */
  let brushReady = $state(false)
  let decontaminate = $state(true)
  let hardEdges = $state(false)
  let brush = $state<Brush>('pan')
  /** Screen pixels; turned into source pixels when a stroke starts. */
  let brushSize = $state(40)
  let scale = $state(1)
  let compare: CompareCanvas | undefined = $state()
  let paint: HTMLCanvasElement | undefined = $state()
  let cursor = $state<{ x: number; y: number } | null>(null)
  let active: { stroke: NobgStroke; pointerId: number; item: Item } | null = null
  /** What the stroke being drawn (or just done) takes, tinted. */
  let zone = $state<{ path: string; item: Item } | null>(null)
  let zoneBusy = false
  let batch = $state<Batch | null>(null)
  let renderTimer: ReturnType<typeof setTimeout> | undefined
  let dragStart: { x: number; y: number; path: string; pointerId: number; button: HTMLButtonElement } | null = null

  const current = $derived(items[selected])
  const activeJob = $derived(items.find((item) => item.stage !== null))
  const batchRunning = $derived(batch !== null && !batch.finished)
  const busy = $derived(activeJob !== undefined || batchRunning)
  const paintScale = $derived(current ? Math.min(1, PAINT_MAX / Math.max(current.info.width ?? 1, current.info.height ?? 1)) : 1)

  // ---- intake -----------------------------------------------------------------

  function add(files: FileInfo[]): void {
    for (const info of files) {
      if (info.kind !== 'image' || info.width === null || info.height === null) {
        toast(t('files.unsupported', { name: info.name, ext: info.ext }))
        continue
      }
      items.push({
        info,
        mask: null,
        result: null,
        preview: null,
        stale: false,
        pending: null,
        rendered: [],
        strokes: [],
        redo: [],
        savedPath: null,
        error: null,
        stage: null,
        cancelling: false,
        jobId: null,
        progress: 0,
        gen: 0,
      })
    }
    if (items.length > 0 && selected >= items.length) selected = items.length - 1
  }

  async function loadPacks(): Promise<void> {
    try {
      const packs = await ipc.listPacks()
      ready = PACKS.every((id) => packs.find((p) => p.id === id)?.installed)
      brushReady = packs.some((p) => p.id === 'sam2' && p.installed)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  onMount(() => {
    add(takePending())
    void loadPacks()
    const offFiles = onFiles(add)
    const progress = ipc.onJobProgress((p) => {
      const item = items.find((i) => i.jobId === p.jobId)
      if (item) item.progress = p.fraction
    })
    return () => {
      clearTimeout(renderTimer)
      stopAll()
      stopDrag()
      offFiles()
      progress.then((un) => un())
    }
  })

  // The selected file gets its mask as soon as it can.
  $effect(() => {
    const item = current
    if (item && ready && item.stage === null && !item.error && !item.result) void process(item)
  })

  // The model is loaded and looks at the picture while the brush is picked up.
  const prepared = new Set<string>()
  $effect(() => {
    const mask = current?.mask?.path
    if (brush === 'pan' || !brushReady || !current || !mask || prepared.has(mask)) return
    prepared.add(mask)
    // A failure comes back with the first stroke, where it can be shown.
    ipc.removeBgPrepare(current.info.path, mask).catch(() => prepared.delete(mask))
  })

  // ---- running ----------------------------------------------------------------

  function params(strokes: NobgStroke[]): NobgParams {
    return { decontaminate, hardEdges, strokes }
  }

  /** Mask (when missing) and then a render. */
  async function process(item: Item): Promise<void> {
    if (item.stage !== null || !ready) return
    if (!item.mask) {
      item.stage = 'mask'
      item.cancelling = false
      item.error = null
      item.progress = 0
      const jobId = ipc.newJobId('remove-background')
      item.jobId = jobId
      try {
        item.mask = await ipc.removeBgMask(jobId, item.info.path)
        item.result = null
      } catch (e) {
        item.error = item.cancelling ? { code: 'cancelled', message: 'cancelled' } : ipc.asMoryError(e)
      } finally {
        item.stage = null
        item.jobId = null
        item.cancelling = false
      }
      if (item.error) return
    }
    await render(item)
  }

  /** The whole picture over the existing mask; a newer request replaces an older one. */
  function render(item: Item): Promise<void> {
    return run(item, 'render', async (jobId, mask, strokes) => {
      const result = await ipc.removeBgRender(jobId, item.info.path, mask, params(strokes))
      if (item === current) await decoded(result.path)
      return () => {
        item.result = result
        item.preview = null
        item.stale = false
        item.savedPath = null
      }
    })
  }

  /** Shows the picture as the strokes and options make it now, as soon as it can. */
  async function refresh(item: Item): Promise<void> {
    clearTimeout(renderTimer)
    if (!item.mask || item.stage === 'mask') return
    item.stale = true
    item.savedPath = null
    if ((item.info.width ?? 0) * (item.info.height ?? 0) <= WHOLE_PIXELS) return render(item)
    const gen = item.gen + 1
    await run(item, 'preview', async (jobId, mask, strokes) => {
      const path = await ipc.removeBgPreview(jobId, item.info.path, mask, params(strokes))
      await decoded(path)
      return () => (item.preview = path)
    })
    if (gen === item.gen && item.stale && !item.error) {
      clearTimeout(renderTimer)
      renderTimer = setTimeout(() => void render(item), REST)
    }
  }

  function run(
    item: Item,
    stage: 'preview' | 'render',
    work: (jobId: string, mask: string, strokes: NobgStroke[]) => Promise<() => void>,
  ): Promise<void> {
    const pending = runNow(item, stage, work).finally(() => {
      if (item.pending === pending) item.pending = null
    })
    item.pending = pending
    return pending
  }

  async function runNow(
    item: Item,
    stage: 'preview' | 'render',
    work: (jobId: string, mask: string, strokes: NobgStroke[]) => Promise<() => void>,
  ): Promise<void> {
    if (!item.mask || item.stage === 'mask') return
    const gen = ++item.gen
    if (item.jobId) void ipc.cancelJob(item.jobId)
    const strokes = item.strokes.slice()
    const jobId = ipc.newJobId('remove-background')
    item.jobId = jobId
    item.stage = stage
    item.error = null
    item.progress = 0
    try {
      const done = await work(jobId, item.mask.path, strokes)
      if (gen !== item.gen) return
      done()
      item.rendered = strokes
    } catch (e) {
      if (gen !== item.gen) return
      const err = ipc.asMoryError(e)
      if (err.code !== 'cancelled') item.error = err
    } finally {
      if (gen === item.gen) {
        item.stage = null
        item.jobId = null
        item.cancelling = false
        if (zone?.item === item && active === null) zone = null
        if (item === current) redrawPaint()
      }
    }
  }

  /** Waits until `result` is the whole picture as it is now. */
  async function settle(item: Item): Promise<boolean> {
    clearTimeout(renderTimer)
    while (items.includes(item)) {
      if (item.pending) await item.pending
      else if (item.stale && item.stage === null && !item.error) {
        await render(item)
        // Cancelled, not replaced by a newer run: nothing to wait for.
        if (!item.pending && item.stale) break
      } else break
    }
    return item.result !== null && item.stage === null && !item.stale
  }

  /** The picture is in the webview's cache: swapping it in does not flash. */
  async function decoded(path: string): Promise<void> {
    const img = new Image()
    img.src = ipc.fileUrl(path)
    await img.decode().catch(() => undefined)
  }

  function scheduleRender(item: Item | undefined, delay = 200): void {
    if (!item) return
    clearTimeout(renderTimer)
    renderTimer = setTimeout(() => void refresh(item), delay)
  }

  /** An option shared by all files changed: other results are stale. */
  function optionsChanged(): void {
    for (const item of items) {
      if (item !== current && item.stage === null) {
        item.result = null
        item.preview = null
        item.stale = false
        item.savedPath = null
      }
    }
    scheduleRender(current)
  }

  /** Every file without a result through the batch queue (Phase 12). */
  async function runAll(): Promise<void> {
    if (busy || !ready) return
    const queue = new Batch('remove-background', cancelJobs)
    batch = queue
    await queue.run(
      items
        .filter((item) => !item.result || item.stale)
        .map((item) => ({
          name: item.info.name,
          path: item.info.path,
          run: async (): Promise<Outcome> => {
            item.error = null
            await process(item)
            if (item.result) {
              if (batchPrefs.saveAsDone) await saveItem(item, true, true)
              return { kind: 'done', bytesIn: item.info.bytes, bytesOut: item.result.bytes }
            }
            // process() sets the error while awaited; TypeScript still sees the null above.
            const error = item.error as MoryError | null
            if (!error || error.code === 'cancelled') return { kind: 'cancelled' }
            return { kind: 'failed', error }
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
      if (item.stage === null || !item.jobId || item.cancelling) continue
      item.cancelling = true
      ipc.cancelJob(item.jobId).catch((error) => toast(errorText(ipc.asMoryError(error))))
    }
  }

  // ---- brush ------------------------------------------------------------------

  function cssColor(name: string): string {
    return getComputedStyle(document.documentElement).getPropertyValue(name).trim() || '#888'
  }

  /** A token's colour as numbers, for the tint the backend paints. */
  function cssRgb(name: string): [number, number, number] {
    const ctx = document.createElement('canvas').getContext('2d')
    if (!ctx) return [128, 128, 128]
    ctx.fillStyle = cssColor(name)
    ctx.fillRect(0, 0, 1, 1)
    const [r = 128, g = 128, b = 128] = ctx.getImageData(0, 0, 1, 1).data
    return [r, g, b]
  }

  const strokeColor = (s: NobgStroke): string => (s.keep ? '--ok' : '--danger')

  /** The line of every stroke the picture does not include yet; what it takes is the zone's tint. */
  function redrawPaint(): void {
    const ctx = paint?.getContext('2d')
    if (!ctx || !paint) return
    ctx.clearRect(0, 0, paint.width, paint.height)
    const item = current
    if (!item) return
    const pending = item.strokes.filter((s) => !item.rendered.includes(s))
    if (active?.item === item) pending.push(active.stroke)
    ctx.lineWidth = Math.max(1, (3 / scale) * paintScale)
    ctx.lineCap = 'round'
    ctx.lineJoin = 'round'
    for (const s of pending) {
      ctx.strokeStyle = cssColor(strokeColor(s))
      ctx.beginPath()
      s.points.forEach(([x, y], i) => (i === 0 ? ctx.moveTo(x * paintScale, y * paintScale) : ctx.lineTo(x * paintScale, y * paintScale)))
      if (s.points.length === 1) ctx.lineTo(s.points[0]![0] * paintScale, s.points[0]![1] * paintScale)
      ctx.stroke()
    }
  }

  /** Asks what the stroke takes, over and over while it grows; one question at a time. */
  async function askZone(): Promise<void> {
    if (zoneBusy) return
    zoneBusy = true
    try {
      let asked = 0
      let last: NobgStroke | null = null
      while (active && (active.stroke !== last || active.stroke.points.length !== asked)) {
        const { stroke, item } = active
        last = stroke
        asked = stroke.points.length
        if (!item.mask) return
        const now = { ...stroke, points: stroke.points.slice() }
        const path = await ipc.removeBgZone(
          ipc.newJobId('remove-background'),
          item.info.path,
          item.mask.path,
          item.strokes.slice(),
          now,
          cssRgb(strokeColor(stroke)),
        )
        if (path) await decoded(path)
        // Late: the stroke is already in the picture.
        if (active?.stroke === stroke || (item.strokes.includes(stroke) && !item.rendered.includes(stroke))) {
          zone = path ? { path, item } : null
        }
      }
    } catch {
      // The render after the stroke reports the same error.
    } finally {
      zoneBusy = false
    }
  }

  $effect(() => {
    // Redraw when the file or the layer changes.
    void current
    void paint
    void paintScale
    redrawPaint()
  })

  function brushDown(e: PointerEvent): void {
    if (e.button !== 0 || brush === 'pan' || !compare || !current?.mask || !brushReady) return
    e.preventDefault()
    // The whole picture waits until the brush rests again.
    clearTimeout(renderTimer)
    const p = compare.clientToImage(e.clientX, e.clientY)
    const keep = (brush === 'keep') !== e.altKey
    active = {
      pointerId: e.pointerId,
      stroke: { keep, size: brushSize / scale, points: [[p.x, p.y]] },
      item: current,
    }
    zone = null
    ;(e.currentTarget as Element).setPointerCapture(e.pointerId)
    redrawPaint()
    void askZone()
  }

  function brushMove(e: PointerEvent): void {
    if (!compare) return
    const p = compare.clientToImage(e.clientX, e.clientY)
    cursor = p
    if (!active || e.pointerId !== active.pointerId) return
    const points = active.stroke.points
    const last = points[points.length - 1]!
    // Less than two screen pixels adds nothing.
    if (Math.hypot(p.x - last[0], p.y - last[1]) * scale < 2) return
    points.push([p.x, p.y])
    redrawPaint()
    void askZone()
  }

  function brushUp(e: PointerEvent): void {
    if (!active || e.pointerId !== active.pointerId) return
    const { stroke, item } = active
    active = null
    const el = e.currentTarget as Element
    if (el.hasPointerCapture(e.pointerId)) el.releasePointerCapture(e.pointerId)
    if (!items.includes(item)) return
    item.strokes.push(stroke)
    item.redo = []
    void refresh(item)
  }

  function undo(): void {
    const item = current
    const stroke = item?.strokes.pop()
    if (!item || !stroke) return
    item.redo.push(stroke)
    zone = null
    redrawPaint()
    void refresh(item)
  }

  function redo(): void {
    const item = current
    const stroke = item?.redo.pop()
    if (!item || !stroke) return
    item.strokes.push(stroke)
    redrawPaint()
    void refresh(item)
  }

  // ---- saving (same flow as the other tools) -------------------------------------

  function isCurrentResult(item: Item, result: StagedResult): boolean {
    return items.includes(item) && item.stage === null && item.result === result
  }

  async function saveItem(item: Item, quiet = false, unattended = false): Promise<string | null> {
    if (!(await settle(item)) || !item.result) return null
    const result = item.result
    const args = {
      staged: result.path,
      source: item.info.path,
      tool: 'remove-background' as const,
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
    if (!(await settle(item)) || !item.result) return
    const result = item.result
    const dest = await save({ defaultPath: item.info.name.replace(/\.[^.]+$/, '.png'), filters: [{ name: 'PNG', extensions: ['png'] }] })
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

  /** Renders whatever is missing through the batch queue, then saves all. */
  async function saveAll(): Promise<void> {
    if (busy || !ready) return
    if (items.some((item) => !item.result || item.stale)) {
      await runAll()
      if (batch?.stopping) return
    }
    let last: string | null = null
    for (const item of [...items]) last = (await saveItem(item, true)) ?? last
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
    if (!(await settle(item)) || !item.result) return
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
      cancelJobs()
      e.preventDefault()
      e.stopPropagation()
      return
    }
    const item = current
    const plain = !e.ctrlKey && !e.metaKey && !e.altKey
    if (plain && ready && item) {
      const k = e.key.toLowerCase()
      const keys: Record<string, () => void> = {
        b: () => (brush = 'keep'),
        e: () => (brush = 'remove'),
        v: () => (brush = 'pan'),
        x: () => {
          if (brush !== 'pan') brush = brush === 'keep' ? 'remove' : 'keep'
        },
        '[': () => (brushSize = Math.max(2, Math.round(brushSize / 1.25))),
        ']': () => (brushSize = Math.min(800, Math.round(brushSize * 1.25))),
      }
      const handler = keys[k]
      if (handler) {
        handler()
        e.preventDefault()
        return
      }
    }
    switch (action) {
      case 'undo':
        undo()
        break
      case 'redo':
        redo()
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
    const item = items[i]
    if (!item || item.stage !== null) return
    items.splice(i, 1)
    if (selected >= items.length) selected = Math.max(0, items.length - 1)
  }
</script>

<svelte:window onkeydowncapture={onKey} onpointermove={moveDrag} onpointerup={(e) => stopDrag(e.pointerId)} onpointercancel={(e) => stopDrag(e.pointerId)} />

{#snippet brushLayer()}
  {#if current?.mask}
    {#if zone && zone.item === current}
      <img class="zone" src={ipc.fileUrl(zone.path)} alt="" draggable="false" />
    {/if}
    <canvas
      class="paint"
      bind:this={paint}
      width={Math.max(1, Math.round((current.info.width ?? 1) * paintScale))}
      height={Math.max(1, Math.round((current.info.height ?? 1) * paintScale))}
    ></canvas>
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      class="hit"
      class:on={brush !== 'pan'}
      onpointerdown={brushDown}
      onpointermove={brushMove}
      onpointerup={brushUp}
      onpointercancel={brushUp}
      onpointerleave={() => (cursor = null)}
    ></div>
    {#if cursor && brush !== 'pan'}
      <svg class="cursor" viewBox="0 0 {current.info.width} {current.info.height}" preserveAspectRatio="none">
        <circle cx={cursor.x} cy={cursor.y} r={brushSize / 2 / scale} stroke-width={1.5 / scale} />
      </svg>
    {/if}
  {/if}
{/snippet}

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
              {#if item.error}
                <span class="error-text">{errorText(item.error)}</span>
              {:else if item.result}
                {item.result.width} × {item.result.height} · {formatBytes(item.result.bytes)}
              {:else}
                <span class="muted">{item.info.width} × {item.info.height}</span>
              {/if}
            </span>
          </span>
          {#if item.stage === 'mask' || (item.stage && !item.result)}<SawBar fraction={item.progress} />{/if}
        </button>
        <button class="btn ghost x" title={t('files.remove')} disabled={item.stage !== null} onclick={() => removeItem(i)}>×</button>
      </div>
    {/each}
    {#if items.length > 0}<AddFilesButton />{/if}
  </aside>

  <!-- preview -->
  <main class="preview well">
    {#if ready === false}
      <PackGate bundles={['cutout']} reason={t('nobg.needsPacks')} onChange={() => void loadPacks()} />
    {:else if !current}
      <div class="empty"><EmptyIntake /></div>
    {:else}
      <CompareCanvas
        bind:this={compare}
        bind:scale
        before={current.info.path}
        after={current.preview ?? current.result?.path ?? null}
        width={current.info.width ?? 1}
        height={current.info.height ?? 1}
        checker
        leftPans={brush === 'pan'}
        children={brushLayer}
      />
    {/if}
  </main>

  <!-- settings -->
  <aside class="panel plate rusted beam-l">
    {#if ready === false}
      <!-- the plate in the middle asks for the pack -->
    {:else if ready && current}
      {#if current.mask}
        <p class="small muted">
          {t('nobg.ranOn', { provider: t(`nobg.provider.${current.mask.provider}`), seconds: (current.mask.millis / 1000).toFixed(1) })}
        </p>
      {/if}

      <span class="label">{t('nobg.brush')}</span>
      <div class="segments">
        {#each ['pan', 'keep', 'remove'] as const as b (b)}
          <button class="btn" aria-pressed={brush === b} title={t(`nobg.brush.${b}Tip`)} onclick={() => (brush = b)}>
            {t(`nobg.brush.${b}`)}
          </button>
        {/each}
      </div>
      {#if brush !== 'pan'}
        <label>
          <span class="label">{t('nobg.brushSize', { size: brushSize })}</span>
          <input type="range" min="2" max="400" bind:value={brushSize} />
        </label>
        {#if brushReady}
          <p class="small muted">{t('nobg.brushHint')}</p>
        {:else}
          <p class="small">{t('nobg.brushNeedsPack')}</p>
          <PackBundle id="cutout" onChange={() => void loadPacks()} />
        {/if}
      {/if}

      <label class="check">
        <input type="checkbox" bind:checked={hardEdges} onchange={optionsChanged} />
        {t('nobg.hardEdges')}
      </label>
      <label class="check">
        <input type="checkbox" bind:checked={decontaminate} onchange={optionsChanged} />
        {t('nobg.decontaminate')}
      </label>

      {#if items.length > 1}
        <button class="btn" disabled={busy} onclick={runAll}>{t('nobg.runAll')}</button>
      {/if}
      {#if items.length > 1 || batch}
        <BatchBar {batch} onClose={() => (batch = null)} />
      {/if}

      {#if activeJob && !batchRunning && (activeJob.stage === 'mask' || !activeJob.result)}
        <JobProgress
          fileName={activeJob.info.name}
          label={activeJob.stage === 'mask' ? t('nobg.findingSubject', { name: activeJob.info.name }) : undefined}
          fraction={activeJob.progress}
          cancelling={activeJob.cancelling}
          onCancel={cancelJobs}
        />
      {/if}

      {#if current.error}
        <p class="error-text small">{errorText(current.error)}</p>
        <button class="btn" onclick={() => {
          current.error = null
          if (current.result) void refresh(current)
        }}>{t('nobg.retry')}</button>
      {/if}

      {#if current.result}
        <div class="result">
          <span>{t('result.size', { w: current.result.width ?? 0, h: current.result.height ?? 0, size: formatBytes(current.result.bytes) })}</span>
          <div class="actions">
            <button class="btn primary" title={keyLabel('Ctrl+S')} disabled={current.stage === 'mask'} onclick={() => saveItem(current)}>{t('action.save')}</button>
            <button class="btn" title={keyLabel('Ctrl+Shift+S')} disabled={current.stage === 'mask'} onclick={() => saveAs(current)}>{t('action.saveAs')}</button>
            <button class="btn" title={keyLabel('Ctrl+C')} disabled={current.stage === 'mask'} onclick={() => copy(current)}>{t('action.copy')}</button>
            <button class="btn drag-file" disabled={current.stage !== null || current.stale} onpointerdown={(e) => startDrag(e, current.result!.path)} onlostpointercapture={(e) => stopDrag(e.pointerId)}>{t('action.dragFile')}</button>
            {#if current.savedPath}
              <button class="btn" onclick={() => showInFolder(current.savedPath!)}>{t('action.showInFolder')}</button>
            {/if}
            {#if items.length > 1}
              <button class="btn" title={keyLabel('Ctrl+Alt+S')} disabled={busy} onclick={saveAll}>{t('action.saveAll')}</button>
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

  /* Brush layers, in image units inside the canvas. */
  .zone,
  .paint,
  .hit,
  .cursor {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }

  .zone {
    opacity: 0.5;
    pointer-events: none;
  }

  .paint {
    pointer-events: none;
  }

  .hit {
    pointer-events: none;
  }

  .hit.on {
    pointer-events: auto;
    cursor: none;
  }

  .cursor {
    overflow: visible;
    pointer-events: none;
  }

  .cursor circle {
    fill: none;
    stroke: var(--text-bright);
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

  .segments {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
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

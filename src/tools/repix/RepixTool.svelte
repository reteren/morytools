<!--
  Repix (docs/tools/repix.md): any picture into a pixel-art sprite, then a few
  pixel tools to touch it up. Ported from the author's Repix.

    file list (left) · the sprite, zoomable, with the tools (center) · options (right)

  The background mask comes from Remove background's model (remove_bg_mask,
  BiRefNet from the packs): once per file, at full resolution. Size,
  threshold and colors re-render over that mask without the model, and start
  the hand edits over (as in Repix). Edits are painted live on a canvas and
  kept as a list; Rust replays the same list into the file that is saved
  (repix_edit), so no pixels cross IPC.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { save } from '@tauri-apps/plugin-dialog'
  import { confirm } from '../../lib/stores/confirm.svelte'
  import { revealItemInDir } from '@tauri-apps/plugin-opener'

  import AddFilesButton from '../../lib/components/AddFilesButton.svelte'
  import ColorField from '../../lib/components/ColorField.svelte'
  import EmptyIntake from '../../lib/components/EmptyIntake.svelte'
  import ImageCanvas from '../../lib/components/ImageCanvas.svelte'
  import JobProgress from '../../lib/components/JobProgress.svelte'
  import PackBundle from '../../lib/components/PackBundle.svelte'
  import SawBar from '../../lib/components/SawBar.svelte'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { formatBytes } from '../../lib/format'
  import { actionFor, isEditable, shortcutKey, keyLabel, modKey } from '../../lib/keys'
  import { app, onFiles, screenGuard, takePending, toast, toastSaved } from '../../lib/stores/app.svelte'
  import type { FileInfo, MoryError, NobgMask, RepixEdit, RepixParams, RepixRect, RepixResult, StagedResult } from '../../lib/types'
  import { applyEdit, applyEdits, line, pixelAt, setPixel, toHex, topColors, type Rgb } from './edit'

  interface Item {
    info: FileInfo
    mask: NobgMask | null
    /** The sprite before hand edits. */
    base: RepixResult | null
    baseImage: ImageData | null
    /** `baseImage` with `edits` on top: what the canvas shows. */
    work: ImageData | null
    edits: RepixEdit[]
    redo: RepixEdit[]
    /** The file Save and Copy take: the base, or the base with the edits. */
    result: StagedResult | null
    /** Edits not in `result` yet. */
    dirty: boolean
    syncing: Promise<void> | null
    savedPath: string | null
    error: MoryError | null
    stage: 'mask' | 'render' | null
    cancelling: boolean
    jobId: string | null
    progress: number
    gen: number
  }

  type Tool = 'draw' | 'erase' | 'fill' | 'pick' | 'select'

  const PACKS = ['onnxruntime', 'birefnet'] as const
  const SIZES = [16, 32, 64, 128, 256]
  /** Largest side the engine takes (crates/mory-tools/src/repix MAX_SIZE). */
  const MAX_SIZE = 1024
  const TOOLS: Tool[] = ['draw', 'erase', 'fill', 'pick', 'select']
  const TOOL_KEYS: Record<string, Tool> = { b: 'draw', e: 'erase', g: 'fill', i: 'pick', m: 'select' }

  let items = $state<Item[]>([])
  let selected = $state(0)
  let ready = $state<boolean | null>(null)

  let size = $state(64)
  let removeBg = $state(true)
  let threshold = $state(0.5)
  let limitColors = $state(false)
  let colors = $state(16)
  let dither = $state(false)

  let tool = $state<Tool>('draw')
  let color = $state<Rgb>([0, 0, 0])
  let tolerance = $state(12)
  let grid = $state(true)
  let selection = $state<RepixRect | null>(null)
  let scale = $state(1)
  /** Bumped whenever `current.work` changes; ImageData is not reactive. */
  let version = $state(0)

  let view: ImageCanvas | undefined = $state()
  let screen: HTMLCanvasElement | undefined = $state()
  let stroke: { pointerId: number; last: [number, number]; pixels: [number, number][]; seen: Set<number> } | null = null
  let selecting: { pointerId: number; anchor: [number, number]; moved: boolean } | null = null
  let picking: number | null = null
  let batchCancelled = false
  let renderTimer: ReturnType<typeof setTimeout> | undefined
  let editTimer: ReturnType<typeof setTimeout> | undefined
  let dragStart: { x: number; y: number; path: string; pointerId: number; button: HTMLButtonElement } | null = null

  const current = $derived(items[selected])
  const activeJob = $derived(items.find((item) => item.stage !== null))
  const busy = $derived(activeJob !== undefined)
  const needsPacks = $derived(removeBg && ready === false)
  const swatches = $derived.by(() => {
    void version
    return current?.work ? topColors(current.work, 14) : []
  })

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
        base: null,
        baseImage: null,
        work: null,
        edits: [],
        redo: [],
        result: null,
        dirty: false,
        syncing: null,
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
      clearTimeout(editTimer)
      cancelJobs()
      stopDrag()
      offFiles()
      progress.then((un) => un())
    }
  })

  // The selected file gets its sprite as soon as it can.
  $effect(() => {
    const item = current
    if (item && item.stage === null && !item.error && !item.base && !(removeBg && !ready)) void process(item)
  })

  // A new file starts without a selection.
  $effect(() => {
    void selected
    selection = null
  })

  // ---- running ----------------------------------------------------------------

  function params(): RepixParams {
    return { size, removeBg, threshold, limitColors, colors, dither }
  }

  async function process(item: Item): Promise<void> {
    if (item.stage !== null) return
    if (removeBg && !item.mask) {
      if (!ready) return
      item.stage = 'mask'
      item.cancelling = false
      item.error = null
      item.progress = 0
      const jobId = ipc.newJobId('repix')
      item.jobId = jobId
      try {
        item.mask = await ipc.removeBgMask(jobId, item.info.path)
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

  async function loadImage(path: string): Promise<ImageData> {
    const img = new Image()
    img.crossOrigin = 'anonymous'
    img.src = ipc.fileUrl(path)
    await img.decode()
    const canvas = document.createElement('canvas')
    canvas.width = img.naturalWidth
    canvas.height = img.naturalHeight
    const ctx = canvas.getContext('2d', { willReadFrequently: true })!
    ctx.drawImage(img, 0, 0)
    return ctx.getImageData(0, 0, canvas.width, canvas.height)
  }

  /** The sprite from the picture (and the mask); drops the hand edits. */
  async function render(item: Item): Promise<void> {
    if (item.stage === 'mask') return
    const gen = ++item.gen
    if (item.jobId) void ipc.cancelJob(item.jobId)
    const jobId = ipc.newJobId('repix')
    item.jobId = jobId
    item.stage = 'render'
    item.error = null
    item.progress = 0
    try {
      const base = await ipc.repixRender(jobId, item.info.path, removeBg ? (item.mask?.path ?? null) : null, params())
      const image = await loadImage(base.path)
      if (gen !== item.gen) return
      if (item.edits.length > 0) toast(t('repix.editsDropped'))
      item.base = base
      item.baseImage = image
      item.work = new ImageData(new Uint8ClampedArray(image.data), image.width, image.height)
      item.edits = []
      item.redo = []
      item.dirty = false
      item.result = { path: base.path, bytes: base.bytes, width: base.width, height: base.height }
      item.savedPath = null
      selection = null
      version++
    } catch (e) {
      if (gen !== item.gen) return
      const err = ipc.asMoryError(e)
      if (err.code !== 'cancelled') item.error = err
    } finally {
      if (gen === item.gen) {
        item.stage = null
        item.jobId = null
        item.cancelling = false
      }
    }
  }

  /** An option shared by all files changed: every sprite is stale. */
  function optionsChanged(): void {
    for (const item of items) {
      if (item === current || item.stage !== null) continue
      item.base = null
      item.baseImage = null
      item.work = null
      item.edits = []
      item.redo = []
      item.result = null
      item.savedPath = null
    }
    const item = current
    if (!item || (removeBg && !ready)) return
    clearTimeout(renderTimer)
    renderTimer = setTimeout(() => void process(item), 120)
  }

  function cancelJobs(): void {
    batchCancelled = true
    for (const item of items) {
      if (item.stage === null || !item.jobId || item.cancelling) continue
      item.cancelling = true
      ipc.cancelJob(item.jobId).catch((error) => toast(errorText(ipc.asMoryError(error))))
    }
  }

  // ---- edits ------------------------------------------------------------------

  function redraw(): void {
    const ctx = screen?.getContext('2d')
    const work = current?.work
    if (!ctx || !work) return
    ctx.putImageData(work, 0, 0)
  }

  $effect(() => {
    void version
    void screen
    void current
    redraw()
  })

  /** Writes the edits into a staged file for Save and Copy. */
  function syncEdits(item: Item): Promise<void> {
    clearTimeout(editTimer)
    const base = item.base
    if (!base) return Promise.resolve()
    const edits = item.edits.slice()
    const gen = item.gen
    const run = async () => {
      if (edits.length === 0) {
        item.result = { path: base.path, bytes: base.bytes, width: base.width, height: base.height }
      } else {
        try {
          const result = await ipc.repixEdit(base.path, edits)
          if (gen !== item.gen || item.base !== base) return
          item.result = result
        } catch (e) {
          toast(errorText(ipc.asMoryError(e)))
          return
        }
      }
      if (item.edits.length === edits.length) item.dirty = false
    }
    const promise = run().finally(() => {
      if (item.syncing === promise) item.syncing = null
    })
    item.syncing = promise
    return promise
  }

  function editsChanged(item: Item): void {
    item.dirty = true
    item.savedPath = null
    version++
    clearTimeout(editTimer)
    editTimer = setTimeout(() => void syncEdits(item), 250)
  }

  /** Before Save / Copy / drag: the file must have every edit. */
  async function settled(item: Item): Promise<boolean> {
    if (item.dirty) await syncEdits(item)
    else if (item.syncing) await item.syncing
    return !item.dirty
  }

  function commit(item: Item, edit: RepixEdit, applied = true): void {
    if (!item.work) return
    if (!applied) applyEdit(item.work, edit)
    item.edits.push(edit)
    item.redo = []
    editsChanged(item)
  }

  function rebuild(item: Item): void {
    if (!item.baseImage) return
    const work = new ImageData(new Uint8ClampedArray(item.baseImage.data), item.baseImage.width, item.baseImage.height)
    applyEdits(work, item.edits)
    item.work = work
    editsChanged(item)
  }

  function undo(): void {
    const item = current
    const edit = item?.edits.pop()
    if (!item || !edit) return
    item.redo.push(edit)
    rebuild(item)
  }

  function redo(): void {
    const item = current
    const edit = item?.redo.pop()
    if (!item || !edit || !item.work) return
    item.edits.push(edit)
    applyEdit(item.work, edit)
    editsChanged(item)
  }

  function clearSelection(): void {
    const item = current
    if (!item?.work || !selection) return
    commit(item, { kind: 'clear', rect: selection }, false)
  }

  // ---- canvas input -----------------------------------------------------------

  function toPixel(e: PointerEvent): [number, number] {
    const p = view!.clientToImage(e.clientX, e.clientY)
    return [Math.floor(p.x), Math.floor(p.y)]
  }

  function inside(img: ImageData, [x, y]: [number, number]): boolean {
    if (x < 0 || y < 0 || x >= img.width || y >= img.height) return false
    if (!selection) return true
    return x >= selection[0] && x <= selection[2] && y >= selection[1] && y <= selection[3]
  }

  function clamp(img: ImageData, [x, y]: [number, number]): [number, number] {
    return [Math.max(0, Math.min(img.width - 1, x)), Math.max(0, Math.min(img.height - 1, y))]
  }

  /** The color under the cursor, unless it is transparent. */
  function pickAt(img: ImageData, p: [number, number]): boolean {
    const [x, y] = clamp(img, p)
    const [r, g, b, a] = pixelAt(img, x, y)
    if (a === 0) return false
    color = [r, g, b]
    return true
  }

  function paintStroke(img: ImageData, pixels: [number, number][]): void {
    if (!stroke) return
    const value = tool === 'draw' ? color : null
    for (const p of pixels) {
      if (!inside(img, p)) continue
      const key = p[1] * img.width + p[0]
      if (stroke.seen.has(key)) continue
      stroke.seen.add(key)
      stroke.pixels.push(p)
      setPixel(img, p[0], p[1], value)
    }
    redraw()
  }

  function onDown(e: PointerEvent): void {
    const item = current
    const img = item?.work
    if (!item || !img || !view || item.stage !== null) return
    const p = toPixel(e)
    const target = e.currentTarget as Element
    if (e.button === 2) {
      e.preventDefault()
      picking = e.pointerId
      target.setPointerCapture(e.pointerId)
      pickAt(img, p)
      return
    }
    if (e.button !== 0) return
    e.preventDefault()
    switch (tool) {
      case 'draw':
      case 'erase':
        // A stroke starts on the sprite, though it may wander off while held.
        if (p[0] < 0 || p[1] < 0 || p[0] >= img.width || p[1] >= img.height) return
        stroke = { pointerId: e.pointerId, last: p, pixels: [], seen: new Set() }
        target.setPointerCapture(e.pointerId)
        paintStroke(img, [p])
        break
      case 'fill': {
        if (!inside(img, p)) return
        commit(item, { kind: 'fill', x: p[0], y: p[1], color: [...color], tolerance, global: modKey(e), selection }, false)
        break
      }
      case 'pick':
        if (pickAt(img, p)) tool = 'draw'
        break
      case 'select':
        selecting = { pointerId: e.pointerId, anchor: clamp(img, p), moved: false }
        target.setPointerCapture(e.pointerId)
        break
    }
  }

  function onMove(e: PointerEvent): void {
    const img = current?.work
    if (!img || !view) return
    if (picking === e.pointerId) {
      pickAt(img, toPixel(e))
      return
    }
    if (stroke && e.pointerId === stroke.pointerId) {
      const p = toPixel(e)
      paintStroke(img, line(stroke.last, p))
      stroke.last = p
      return
    }
    if (selecting && e.pointerId === selecting.pointerId) {
      const [cx, cy] = clamp(img, toPixel(e))
      const [ax, ay] = selecting.anchor
      if (cx !== ax || cy !== ay) selecting.moved = true
      if (selecting.moved) selection = [Math.min(ax, cx), Math.min(ay, cy), Math.max(ax, cx), Math.max(ay, cy)]
    }
  }

  function onUp(e: PointerEvent): void {
    const target = e.currentTarget as Element
    if (target.hasPointerCapture(e.pointerId)) target.releasePointerCapture(e.pointerId)
    if (picking === e.pointerId) picking = null
    const item = current
    if (stroke && e.pointerId === stroke.pointerId) {
      const done = stroke
      stroke = null
      if (item && done.pixels.length > 0) {
        commit(item, { kind: 'pixels', color: tool === 'draw' ? [...color] : null, pixels: done.pixels })
      }
      return
    }
    if (selecting && e.pointerId === selecting.pointerId) {
      // A plain click clears the selection.
      if (!selecting.moved) selection = null
      selecting = null
    }
  }

  const gridPath = $derived.by(() => {
    const s = current?.base?.width ?? 0
    let d = ''
    for (let i = 1; i < s; i++) d += `M${i} 0V${s}M0 ${i}H${s}`
    return d
  })

  // ---- saving (same flow as the other tools) ----------------------------------

  function isCurrentResult(item: Item, result: StagedResult): boolean {
    return items.includes(item) && item.stage === null && item.result === result && !item.dirty
  }

  async function saveItem(item: Item, quiet = false): Promise<string | null> {
    if (!item.base || item.stage !== null || !(await settled(item)) || !item.result) return null
    const result = item.result
    const args = {
      staged: result.path,
      source: item.info.path,
      tool: 'repix' as const,
      width: result.width,
      height: result.height,
      overwrite: false,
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
    if (!item.base || item.stage !== null || !(await settled(item)) || !item.result) return
    const result = item.result
    const dest = await save({
      defaultPath: item.info.name.replace(/\.[^.]+$/, `_${result.width}x${result.height}.png`),
      filters: [{ name: 'PNG', extensions: ['png'] }],
    })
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

  /** Makes whatever is missing, one file after another, and saves all. */
  async function saveAll(): Promise<void> {
    if (busy || (removeBg && !ready)) return
    batchCancelled = false
    let last: string | null = null
    for (const item of [...items]) {
      if (batchCancelled) break
      if (!item.base) await process(item)
      last = (await saveItem(item, true)) ?? last
    }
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
    if (!item.base || item.stage !== null || !(await settled(item)) || !item.result) return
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

  function startDrag(e: PointerEvent, item: Item): void {
    if (e.button !== 0 || e.pointerType !== 'mouse' || !item.result || item.dirty) return
    e.preventDefault()
    stopDrag()
    const button = e.currentTarget as HTMLButtonElement
    button.setPointerCapture(e.pointerId)
    dragStart = { x: e.clientX, y: e.clientY, path: item.result.path, pointerId: e.pointerId, button }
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
    if (action === 'back') {
      if (busy) cancelJobs()
      else if (selection) selection = null
      else return
      e.preventDefault()
      e.stopPropagation()
      return
    }
    const item = current
    const plain = !e.ctrlKey && !e.metaKey && !e.altKey
    if (plain && item?.work) {
      if (e.key === 'Delete') {
        clearSelection()
        e.preventDefault()
        return
      }
      const next = TOOL_KEYS[shortcutKey(e)]
      if (next) {
        tool = next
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

{#snippet sprite()}
  {#if current?.base}
    {@const s = current.base.width}
    {@const cell = Math.max(2, s / 16)}
    <div class="checker" style:background-size="{cell}px {cell}px" style:background-position="0 0, {cell / 2}px {cell / 2}px"></div>
    <canvas class="sprite" bind:this={screen} width={s} height={current.base.height}></canvas>
    {#if grid && scale >= 6}
      <svg class="overlay" viewBox="0 0 {s} {current.base.height}" preserveAspectRatio="none">
        <path class="grid" d={gridPath} stroke-width={1 / scale} />
      </svg>
    {/if}
    {#if selection}
      <svg class="overlay" viewBox="0 0 {s} {current.base.height}" preserveAspectRatio="none">
        <rect
          class="marquee"
          x={selection[0]}
          y={selection[1]}
          width={selection[2] - selection[0] + 1}
          height={selection[3] - selection[1] + 1}
          stroke-width={1.5 / scale}
          stroke-dasharray="{4 / scale} {3 / scale}"
        />
      </svg>
    {/if}
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      class="hit"
      class:cross={tool !== 'select'}
      onpointerdown={onDown}
      onpointermove={onMove}
      onpointerup={onUp}
      onpointercancel={onUp}
      oncontextmenu={(e) => e.preventDefault()}
    ></div>
  {/if}
{/snippet}

<div class="tool">
  <!-- file list -->
  <aside class="files well beam-r">
    {#each items as item, i (item.info.path + i)}
      <div class="file" class:active={i === selected}>
        <button class="pick" onclick={() => (selected = i)}>
          <img src={ipc.fileUrl(item.info.path)} alt="" />
          <span class="meta">
            <span class="fname">{item.info.name}</span>
            <span class="status small">
              {#if item.error}
                <span class="error-text">{errorText(item.error)}</span>
              {:else if item.base}
                {item.base.width} × {item.base.height}
              {:else}
                <span class="muted">{item.info.width} × {item.info.height}</span>
              {/if}
            </span>
          </span>
          {#if item.stage}<SawBar fraction={item.progress} />{/if}
        </button>
        <button class="btn ghost x" title={t('files.remove')} disabled={item.stage !== null} onclick={() => removeItem(i)}>×</button>
      </div>
    {/each}
    {#if items.length > 0}<AddFilesButton />{/if}
  </aside>

  <!-- sprite -->
  <main class="preview well">
    {#if !current}
      <div class="empty"><EmptyIntake /></div>
    {:else if current.base}
      <ImageCanvas
        bind:this={view}
        bind:scale
        path={current.base.path}
        width={current.base.width}
        height={current.base.height}
        fitKey={`${current.info.path}\u0000${current.base.width}`}
        padding={24}
        pixelated
        children={sprite}
      />
    {/if}
  </main>

  <!-- settings -->
  <aside class="panel plate rusted beam-l">
    <span class="label">{t('repix.size')}</span>
    <!-- Any size typed in (author, 3.0.0); the sprite is always square, so one number. -->
    <label class="own-size" title={t('repix.ownSizeTip', { max: MAX_SIZE })}>
      <input
        class="field"
        type="number"
        min="1"
        max={MAX_SIZE}
        step="1"
        value={size}
        onchange={(e) => {
          const v = Math.round(Number(e.currentTarget.value))
          if (!Number.isFinite(v) || v < 1) {
            e.currentTarget.value = String(size)
            return
          }
          const next = Math.min(MAX_SIZE, v)
          e.currentTarget.value = String(next)
          if (next === size) return
          size = next
          optionsChanged()
        }}
      />
      <span class="small">× {size} px</span>
    </label>
    <div class="segments sizes">
      {#each SIZES as s (s)}
        <button class="btn" aria-pressed={size === s} onclick={() => {
          size = s
          optionsChanged()
        }}>{s}</button>
      {/each}
    </div>

    <label class="check">
      <input type="checkbox" bind:checked={removeBg} onchange={optionsChanged} />
      {t('repix.removeBg')}
    </label>
    {#if removeBg}
      {#if needsPacks}
        <p class="small">{t('repix.needsPacks')}</p>
        <PackBundle id="cutout" onChange={() => void loadPacks()} />
      {:else}
        <label title={t('repix.thresholdTip')}>
          <span class="label">{t('repix.threshold', { value: threshold.toFixed(2) })}</span>
          <input type="range" min="0" max="1" step="0.01" bind:value={threshold} onchange={optionsChanged} />
        </label>
      {/if}
    {/if}

    <label class="check">
      <input type="checkbox" bind:checked={limitColors} onchange={optionsChanged} />
      {t('repix.limitColors')}
    </label>
    {#if limitColors}
      <label>
        <span class="label">{t('repix.colors', { count: colors })}</span>
        <input type="range" min="2" max="64" bind:value={colors} onchange={optionsChanged} />
      </label>
      <label class="check">
        <input type="checkbox" bind:checked={dither} onchange={optionsChanged} />
        {t('repix.dither')}
      </label>
    {/if}

    {#if current?.work}
      <div class="divider"></div>
      <span class="label">{t('repix.tools')}</span>
      <div class="segments">
        {#each TOOLS as id (id)}
          <button class="btn" aria-pressed={tool === id} title={t(`repix.tool.${id}Tip`)} onclick={() => (tool = id)}>
            {t(`repix.tool.${id}`)}
          </button>
        {/each}
      </div>
      {#if tool === 'fill'}
        <label>
          <span class="label">{t('repix.tolerance', { value: tolerance })}</span>
          <input type="range" min="0" max="100" bind:value={tolerance} />
        </label>
      {/if}
      <div class="colors">
        <span class="current" style:background={toHex(color)} title={t('repix.color')}></span>
        {#each swatches as c (toHex(c))}
          <button
            class="swatch"
            class:on={toHex(c) === toHex(color)}
            style:background={toHex(c)}
            title={toHex(c).toUpperCase()}
            aria-label={toHex(c).toUpperCase()}
            onclick={() => (color = c)}
          ></button>
        {/each}
      </div>
      <ColorField bind:color />
      <label class="check">
        <input type="checkbox" bind:checked={grid} />
        {t('repix.grid')}
      </label>
      {#if selection}
        <p class="small muted">{t('repix.selection', { w: selection[2] - selection[0] + 1, h: selection[3] - selection[1] + 1 })}</p>
      {/if}
      <p class="small muted">{t('repix.hint')}</p>
    {/if}

    {#if activeJob}
      <JobProgress
        fileName={activeJob.info.name}
        label={activeJob.stage === 'mask' ? t('repix.findingSubject', { name: activeJob.info.name }) : undefined}
        fraction={activeJob.progress}
        cancelling={activeJob.cancelling}
        onCancel={cancelJobs}
      />
    {/if}

    {#if current?.error}
      <p class="error-text small">{errorText(current.error)}</p>
      <button class="btn" onclick={() => {
        current.error = null
      }}>{t('repix.retry')}</button>
    {/if}

    {#if current?.result}
      <div class="result">
        <span>{t('result.size', { w: current.result.width ?? 0, h: current.result.height ?? 0, size: formatBytes(current.result.bytes) })}</span>
        <div class="actions">
          <button class="btn primary" title={keyLabel('Ctrl+S')} disabled={current.stage !== null} onclick={() => saveItem(current)}>{t('action.save')}</button>
          <button class="btn" title={keyLabel('Ctrl+Shift+S')} disabled={current.stage !== null} onclick={() => saveAs(current)}>{t('action.saveAs')}</button>
          <button class="btn" title={keyLabel('Ctrl+C')} disabled={current.stage !== null} onclick={() => copy(current)}>{t('action.copy')}</button>
          <button class="btn drag-file" disabled={current.stage !== null || current.dirty} onpointerdown={(e) => startDrag(e, current)} onlostpointercapture={(e) => stopDrag(e.pointerId)}>{t('action.dragFile')}</button>
          {#if current.savedPath}
            <button class="btn" onclick={() => showInFolder(current.savedPath!)}>{t('action.showInFolder')}</button>
          {/if}
          {#if items.length > 1}
            <button class="btn" title={keyLabel('Ctrl+Alt+S')} disabled={busy} onclick={saveAll}>{t('action.saveAll')}</button>
          {/if}
        </div>
      </div>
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

  /* Layers over the sprite, in sprite pixels inside the canvas. */
  .checker,
  .sprite,
  .overlay,
  .hit {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }

  .checker {
    background-color: var(--surface-2);
    background-image:
      linear-gradient(45deg, var(--overlay-1) 25%, transparent 25%, transparent 75%, var(--overlay-1) 75%),
      linear-gradient(45deg, var(--overlay-1) 25%, transparent 25%, transparent 75%, var(--overlay-1) 75%);
  }

  .sprite {
    image-rendering: pixelated;
    pointer-events: none;
  }

  .overlay {
    overflow: visible;
    pointer-events: none;
  }

  /* Stroke widths are set in sprite pixels from the zoom: the canvas is
     scaled by a CSS transform, which non-scaling-stroke does not see. */
  .grid {
    fill: none;
    stroke: var(--well-0);
    opacity: 0.45;
  }

  .marquee {
    fill: none;
    stroke: var(--hazard);
  }

  .hit.cross {
    cursor: crosshair;
  }

  .hit {
    cursor: cell;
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

  .own-size {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .own-size .field {
    width: 76px;
  }

  .segments {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  /* All five sizes on one row, with or without the panel's scrollbar. */
  .sizes .btn {
    flex: 1 0 auto;
    padding: 0 11px;
  }

  .divider {
    height: 2px;
    box-shadow: inset 0 1px 0 var(--steel-1), inset 0 2px 0 var(--steel-4);
  }

  .colors {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    align-items: center;
  }

  /* The drawing color: a bigger chip, sunk like a well. */
  .current {
    width: 44px;
    height: 22px;
    box-shadow: var(--sunken), inset 0 0 0 1px var(--well-0);
  }

  .swatch {
    width: 22px;
    height: 22px;
    padding: 0;
    border: 0;
    box-shadow: inset 0 0 0 1px var(--well-0);
    cursor: pointer;
  }

  .swatch.on {
    box-shadow: inset 0 0 0 2px var(--hazard), inset 0 0 0 3px var(--well-0);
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

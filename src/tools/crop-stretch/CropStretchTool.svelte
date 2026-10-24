<!--
  Crop & Stretch for images, GIF and animated WebP (docs/tools/crop-stretch.md).

    file queue (left) · canvas with the crop frame + timeline (center) · fields + actions (right)

  No batch crop (Q9): files go one by one, "Next file" moves down the queue.
  The one batch action is 1/2 · 1/4 (inherited from Resize, which was folded
  in here). Every frame / stretch / time / speed change goes through History,
  so Ctrl+Z / Ctrl+Y undo each action.

  Stretch: the canvas shows the source stretched by (stretch.x, stretch.y),
  so the frame is drawn in display units = source px × stretch. In Stretch
  mode (button or Ctrl held) the handles change the stretch instead of the
  crop; the anchor edge stays pinned on screen, the view edge-scrolls after
  the cursor and glides back to fit on release.
-->
<script lang="ts">
  import { onMount, tick } from 'svelte'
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
  import type {
    AnimationInfo,
    CropRect,
    FileInfo,
    MoryError,
    OutputSize,
    ResampleFilter,
    StagedResult,
  } from '../../lib/types'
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

  /** Output px per source px, per axis. */
  interface Stretch {
    x: number
    y: number
  }

  interface Edit {
    rect: CropRect
    stretch: Stretch
    startMs: number | null
    endMs: number | null
    speed: number
  }

  const MAX_OUTPUT_SIDE = 16384 // mirrors crop_stretch::MAX_OUTPUT_SIDE
  const FILTERS: ResampleFilter[] = ['lanczos', 'bicubic', 'bilinear', 'nearest']
  const ONE: Stretch = { x: 1, y: 1 }

  function sameStretch(a: Stretch, b: Stretch): boolean {
    return a.x === b.x && a.y === b.y
  }

  /** Keeps every output side within 1..MAX_OUTPUT_SIDE px. */
  function clampStretch(s: Stretch, rect: CropRect): Stretch {
    const axis = (v: number, side: number) =>
      Math.min(MAX_OUTPUT_SIDE / side, Math.max(1 / side, Number.isFinite(v) ? v : 1))
    return { x: axis(s.x, rect.width), y: axis(s.y, rect.height) }
  }

  function outputOf(rect: CropRect, s: Stretch): OutputSize {
    return {
      width: Math.max(1, Math.round(rect.width * s.x)),
      height: Math.max(1, Math.round(rect.height * s.y)),
    }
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
  let filter = $state<ResampleFilter>('lanczos')
  let stretchMode = $state(false)
  let ctrlHeld = $state(false)
  let scale = $state(1)
  let canvas = $state<ImageCanvas>()
  let draft = $state<CropRect | null>(null)
  let draftStretch = $state<Stretch | null>(null)
  let gesture: {
    pointerId: number
    target: Element
    kind: 'move' | 'draw' | Handle
    origin: { x: number; y: number }
    from: CropRect
  } | null = null
  // A Stretch-mode handle drag. `anchor` is the pinned point as fractions of
  // the frame; `anchorClient` is where it stays on screen.
  let stretching: {
    pointerId: number
    target: Element
    handle: Handle
    from: Stretch
    rect: CropRect
    anchor: { x: number; y: number }
    anchorClient: { x: number; y: number }
    client: { x: number; y: number }
    shift: boolean
    alt: boolean
    frame: number
  } | null = null
  let dragStart: { x: number; y: number; path: string; pointerId: number; button: HTMLButtonElement } | null = null
  let batchCancelled = false
  const cancelledJobIds = new Set<string>()
  const history = new History()

  const current = $derived(items[selected])
  const busy = $derived(items.some((item) => item.busy))
  const stretchActive = $derived(stretchMode !== ctrlHeld)
  const shownRect = $derived(draft ?? current?.rect)
  const shownStretch = $derived(draftStretch ?? current?.stretch ?? ONE)
  const shownOutput = $derived(current && shownRect ? outputOf(shownRect, shownStretch) : null)
  const stretched = $derived(
    !!current && !!shownOutput && (shownOutput.width !== shownRect!.width || shownOutput.height !== shownRect!.height),
  )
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
        stretch: ONE,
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
      stopStretch()
      offFiles()
      progress.then((un) => un())
    }
  })

  // A committed stretch change (release, Scale field, 1/2, undo) refits the
  // view so the whole stretched image is in frame again.
  let fittedStretch = ''
  $effect(() => {
    const key = current ? `${current.info.path}\u0000${current.stretch.x}\u0000${current.stretch.y}` : ''
    const samePath = !!current && fittedStretch.startsWith(`${current.info.path}\u0000`)
    if (key === fittedStretch) return
    fittedStretch = key
    if (samePath) void tick().then(() => canvas?.fit(true))
  })

  // ---- edits (all undoable) -----------------------------------------------------

  function change(item: Item, patch: Partial<Edit>): void {
    changeMany([[item, patch]])
  }

  /** One undo step for any number of items (1/2 and 1/4 touch them all). */
  function changeMany(patches: [Item, Partial<Edit>][]): void {
    const steps = patches
      .map(([item, patch]) => {
        const next: Edit = {
          rect: item.rect,
          stretch: item.stretch,
          startMs: item.startMs,
          endMs: item.endMs,
          speed: item.speed,
          ...patch,
        }
        const same =
          sameRect(next.rect, item.rect) &&
          sameStretch(next.stretch, item.stretch) &&
          next.startMs === item.startMs &&
          next.endMs === item.endMs &&
          next.speed === item.speed
        const before = {
          rect: item.rect,
          stretch: item.stretch,
          startMs: item.startMs,
          endMs: item.endMs,
          speed: item.speed,
          result: item.result,
          savedPath: item.savedPath,
          error: item.error,
        }
        return same ? null : { item, next, before }
      })
      .filter((step) => step !== null)
    if (steps.length === 0) return
    history.execute({
      do: () => {
        for (const { item, next } of steps) {
          Object.assign(item, next)
          item.result = null
          item.savedPath = null
          item.error = null
        }
      },
      undo: () => {
        for (const { item, before } of steps) Object.assign(item, before)
      },
    })
  }

  function setStretch(item: Item, s: Stretch): void {
    change(item, { stretch: clampStretch(s, item.rect) })
  }

  function setScale(item: Item, value: number): void {
    if (!Number.isFinite(value) || value <= 0) return
    setStretch(item, { x: value, y: value })
  }

  /** The Scale field: the common factor, blank when the axes differ. */
  function scaleValue(s: Stretch): number | '' {
    return s.x === s.y ? Math.round(s.x * 1000) / 1000 : ''
  }

  function chooseFilter(next: ResampleFilter): void {
    if (next === filter) return
    const previous = filter
    const touched = items.filter((item) => item.result || item.error)
    const old = touched.map((item) => ({ item, result: item.result, savedPath: item.savedPath, error: item.error }))
    history.execute({
      do: () => {
        filter = next
        for (const item of touched) {
          item.result = null
          item.savedPath = null
          item.error = null
        }
      },
      undo: () => {
        filter = previous
        for (const { item, result, savedPath, error } of old) Object.assign(item, { result, savedPath, error })
      },
    })
  }

  function setRect(item: Item, rect: CropRect): void {
    const next = clampRect(rect, item.size)
    change(item, { rect: next, stretch: clampStretch(item.stretch, next) })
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

  /** Pointer position in source pixels (the canvas works in stretched units). */
  function imagePoint(e: PointerEvent): { x: number; y: number } {
    const p = canvas?.clientToImage(e.clientX, e.clientY) ?? { x: 0, y: 0 }
    return { x: p.x / shownStretch.x, y: p.y / shownStretch.y }
  }

  function beginGesture(e: PointerEvent, kind: 'move' | 'draw' | Handle): void {
    if (e.button !== 0 || !current || busy) return
    ctrlHeld = e.ctrlKey
    const stretch = stretchMode !== e.ctrlKey
    // Stretch mode has nothing to draw; a click outside the frame is a no-op.
    if (stretch && kind === 'draw') return
    e.preventDefault()
    e.stopPropagation()
    canvas?.focus()
    const target = e.currentTarget as Element
    target.setPointerCapture(e.pointerId)
    if (stretch && kind !== 'move' && kind !== 'draw') {
      beginStretch(e, target, kind)
      return
    }
    gesture = { pointerId: e.pointerId, target, kind, origin: imagePoint(e), from: current.rect }
    draft = current.rect
  }

  // ---- stretch gestures ----------------------------------------------------------

  function beginStretch(e: PointerEvent, target: Element, handle: Handle): void {
    if (!current || !canvas) return
    const rect = current.rect
    const from = current.stretch
    // The opposite edge stays put; Alt pins the center instead. An axis the
    // handle does not move is pinned at its middle.
    const fraction = (grows: boolean, shrinks: boolean) => (e.altKey || (!grows && !shrinks) ? 0.5 : grows ? 0 : 1)
    const anchor = {
      x: fraction(handle.includes('e'), handle.includes('w')),
      y: fraction(handle.includes('s'), handle.includes('n')),
    }
    const anchorClient = canvas.imageToClient(
      (rect.x + anchor.x * rect.width) * from.x,
      (rect.y + anchor.y * rect.height) * from.y,
    )
    stretching = {
      pointerId: e.pointerId,
      target,
      handle,
      from,
      rect,
      anchor,
      anchorClient,
      client: { x: e.clientX, y: e.clientY },
      shift: e.shiftKey,
      alt: e.altKey,
      frame: requestAnimationFrame(edgeScroll),
    }
    draftStretch = from
  }

  /** New stretch from the cursor, then re-pin the anchor under its screen point. */
  function applyStretch(): void {
    const s = stretching
    if (!s || !canvas) return
    const { handle, rect, from, anchorClient: a, client: c } = s
    // Screen distance from the anchor to the cursor along the dragged side.
    const reach = (plus: boolean, minus: boolean, cursor: number, anchor: number, side: number, base: number) => {
      if (!plus && !minus) return base
      const distance = plus ? cursor - anchor : anchor - cursor
      return ((s.alt ? 2 : 1) * distance) / scale / side
    }
    let x = reach(handle.includes('e'), handle.includes('w'), c.x, a.x, rect.width, from.x)
    let y = reach(handle.includes('s'), handle.includes('n'), c.y, a.y, rect.height, from.y)
    if (s.shift) {
      // Keep the proportion: follow the axis that moved more.
      const kx = x / from.x
      const ky = y / from.y
      const k = handle === 'n' || handle === 's' ? ky : handle === 'e' || handle === 'w' ? kx : Math.abs(Math.log(kx)) >= Math.abs(Math.log(ky)) ? kx : ky
      x = from.x * k
      y = from.y * k
    }
    const next = clampStretch({ x, y }, rect)
    draftStretch = next
    canvas.pin(
      (rect.x + s.anchor.x * rect.width) * next.x,
      (rect.y + s.anchor.y * rect.height) * next.y,
      a.x,
      a.y,
    )
  }

  // While the cursor is past the canvas edge the camera keeps following it:
  // the pinned anchor drifts the other way, so the stretch keeps growing.
  function edgeScroll(): void {
    const s = stretching
    if (!s || !canvas) return
    const view = canvas.viewportRect()
    const margin = 12
    const over = (value: number, low: number, high: number) =>
      value < low + margin ? value - low - margin : value > high - margin ? value - high + margin : 0
    const step = (overshoot: number) => Math.max(-40, Math.min(40, overshoot * 0.25))
    const movesX = s.handle.includes('e') || s.handle.includes('w')
    const movesY = s.handle.includes('n') || s.handle.includes('s')
    const dx = movesX ? step(over(s.client.x, view.left, view.right)) : 0
    const dy = movesY ? step(over(s.client.y, view.top, view.bottom)) : 0
    if (dx || dy) {
      s.anchorClient = { x: s.anchorClient.x - dx, y: s.anchorClient.y - dy }
      applyStretch()
    }
    s.frame = requestAnimationFrame(edgeScroll)
  }

  function moveStretch(e: PointerEvent): boolean {
    if (!stretching || e.pointerId !== stretching.pointerId) return false
    stretching.client = { x: e.clientX, y: e.clientY }
    stretching.shift = e.shiftKey
    applyStretch()
    return true
  }

  function stopStretch(): Stretch | null {
    const s = stretching
    if (!s) return null
    cancelAnimationFrame(s.frame)
    if (s.target.hasPointerCapture(s.pointerId)) s.target.releasePointerCapture(s.pointerId)
    stretching = null
    const next = draftStretch
    draftStretch = null
    return next
  }

  function endStretch(e: PointerEvent): boolean {
    if (!stretching || e.pointerId !== stretching.pointerId) return false
    const next = stopStretch()
    if (current && next) setStretch(current, next)
    canvas?.fit(true)
    return true
  }

  function moveGesture(e: PointerEvent): void {
    if (moveStretch(e)) return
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
    if (endStretch(e)) return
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
    else if (e.key === 'Escape' && stretchActive) setStretch(item, ONE)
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
      const output = outputOf(item.rect, item.stretch)
      const resampled = output.width !== item.rect.width || output.height !== item.rect.height
      const result = await ipc.cropStretch(jobId, item.info.path, {
        crop: isFull(item.rect, item.size) ? null : item.rect,
        output: resampled ? output : null,
        filter,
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

  /** 1/2 and 1/4: shrink every file in the list, one undo step, then run them all. */
  async function fraction(divisor: number): Promise<void> {
    if (busy) return
    changeMany(items.map((item) => [item, { stretch: clampStretch({ x: 1 / divisor, y: 1 / divisor }, item.rect) }]))
    batchCancelled = false
    for (const item of [...items]) {
      if (batchCancelled) break
      await run(item)
    }
  }

  function cancelJob(): void {
    batchCancelled = true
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
    if (e.key === 'Control') ctrlHeld = true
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

<svelte:window
  onkeydowncapture={onKey}
  onkeyup={(e) => {
    if (e.key === 'Control') ctrlHeld = false
  }}
  onblur={() => (ctrlHeld = false)}
  onpointermove={(e) => {
    // Ctrl released outside the window never sends keyup; pointers carry the truth.
    ctrlHeld = e.ctrlKey
    moveDrag(e)
  }} onpointerup={(e) => stopDrag(e.pointerId)} onpointercancel={(e) => stopDrag(e.pointerId)} />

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
            fitKey={current.info.path}
            pixelated={filter === 'nearest'}
            width={current.size.width * shownStretch.x}
            height={current.size.height * shownStretch.y}
            onCanvasKeydown={onCanvasKey}
          >
            <!-- svelte-ignore a11y_no_static_element_interactions -->
            <div
              class="overlay"
              class:stretch={stretchActive}
              onpointerdown={(e) => beginGesture(e, 'draw')}
              onpointermove={moveGesture}
              onpointerup={endGesture}
              onpointercancel={endGesture}
            >
              <div
                class="frame"
                style:left="{shownRect.x * shownStretch.x}px"
                style:top="{shownRect.y * shownStretch.y}px"
                style:width="{shownRect.width * shownStretch.x}px"
                style:height="{shownRect.height * shownStretch.y}px"
                style:--line="{1 / scale}px"
                onpointerdown={(e) => beginGesture(e, 'move')}
                onpointermove={moveGesture}
                onpointerup={endGesture}
                onpointercancel={endGesture}
              >
                {#if draft || draftStretch}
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
      <p class="muted small">{t('crop.original', { w: current.size.width, h: current.size.height })}</p>

      <button
        class="btn"
        class:primary={stretchActive}
        aria-pressed={stretchMode}
        title={t('crop.stretchTip')}
        disabled={busy}
        onclick={() => (stretchMode = !stretchMode)}
      >
        {t('crop.stretch')} <kbd>Ctrl</kbd>
      </button>

      <label title={t('crop.scaleHint')}>
        <span class="label">{t('crop.scale')}</span>
        <input
          class="field"
          type="number"
          min="0.01"
          step="0.1"
          placeholder={t('crop.scaleMixed')}
          disabled={busy}
          value={scaleValue(shownStretch)}
          onchange={(e) => {
            setScale(current, e.currentTarget.valueAsNumber)
            e.currentTarget.value = String(scaleValue(current.stretch))
          }}
        />
      </label>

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

      {#if shownOutput}
        <p class="small">{t('crop.output', { w: shownOutput.width, h: shownOutput.height })}</p>
      {/if}

      {#if stretched}
        <label>
          <span class="label">{t('crop.filter')}</span>
          <select class="field" value={filter} disabled={busy} onchange={(e) => chooseFilter(e.currentTarget.value as ResampleFilter)}>
            {#each FILTERS as f (f)}
              <option value={f}>{t(`crop.filter.${f}`)}</option>
            {/each}
          </select>
        </label>
        {#if current.info.pixelArtHint && filter !== 'nearest'}
          <p class="muted small">
            {t('crop.pixelArtHint')}
            <button class="btn" disabled={busy} onclick={() => chooseFilter('nearest')}>{t('crop.useNearest')}</button>
          </p>
        {/if}
      {/if}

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
      <div class="row">
        <button class="btn" disabled={busy} onclick={() => fraction(2)}>{t('crop.half')}</button>
        <button class="btn" disabled={busy} onclick={() => fraction(4)}>{t('crop.quarter')}</button>
      </div>
      {#if items.length > 1}
        <p class="muted small">{t('crop.fractionHint')}</p>
      {/if}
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

  .overlay.stretch {
    cursor: default;
  }

  /* Round handles tell Stretch from Crop at a glance. */
  .overlay.stretch .handle {
    border-radius: 50%;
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

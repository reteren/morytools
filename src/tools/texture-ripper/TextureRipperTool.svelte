<!--
  Texture Ripper (docs/tools/texture-ripper.md): quads over a photo become
  flat rectangles; several regions export as one PNG with transparent gaps.

    file queue (left) · canvas with regions + loupe (center) · live preview + RIP (right)

  Add a region by clicking its four corners in order (TL, TR, BR, BL), or by
  holding the button for a moment and dragging a rectangle: a quick click
  that slips is still a corner, and rectangles too small to mean anything
  are dropped. Corners clicked in so far can be dragged before the fourth.
  Corners move freely (perspective). A corner placed near another region's corner snaps onto
  it, and corners that coincide move together, so boxes can share edges.
  The preview flattens every region live with a CSS matrix3d; RIP renders
  the real PNG in Rust and saves it; then the key shrinks and the result's
  Show in folder / Copy / Drag / Save as appear under it. Every change is
  one undo step.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { save } from '@tauri-apps/plugin-dialog'
  import { revealItemInDir } from '@tauri-apps/plugin-opener'
  import { confirm } from '../../lib/stores/confirm.svelte'

  import AddFilesButton from '../../lib/components/AddFilesButton.svelte'
  import EmptyIntake from '../../lib/components/EmptyIntake.svelte'
  import ImageCanvas from '../../lib/components/ImageCanvas.svelte'
  import Icon from '../../lib/components/Icon.svelte'
  import SawSpinner from '../../lib/components/SawSpinner.svelte'
  import { History } from '../../lib/history'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { actionFor, isEditable } from '../../lib/keys'
  import { onFiles, screenGuard, takePending, toast, toastSaved } from '../../lib/stores/app.svelte'
  import type { FileInfo, RipPoint, RipRegion, StagedResult } from '../../lib/types'
  import {
    at,
    autoSize,
    clampPoint,
    cornersNear,
    flattenTransform,
    insideQuad,
    moveQuadInside,
    polygonPoints,
    rectQuad,
    snapPoint,
    withCorner,
    type CornerRef,
    type Quad,
  } from './quad'

  interface Item {
    info: FileInfo
    regions: RipRegion[]
    result: StagedResult | null
    savedPath: string | null
    busy: boolean
    jobId: string | null
  }

  const LOUPE = 120 // px on screen
  const ZOOM = 4
  const SNAP_PX = 10 // screen px
  // Holding the button this long before moving draws a rectangle; a quicker
  // press is a click, even if the mouse slips while it is released.
  const HOLD_MS = 250
  const MIN_RECT_PX = 25 // screen px, the shorter side of a drawn rectangle
  // A dragged corner follows the mouse at a third of its speed, for precise placement.
  const CORNER_GAIN = 1 / 3
  // The previews fit the column's measured width less the well's padding and
  // the piece's frame: a fixed width ignored the girder and the scroll bar
  // and scrolled sideways.
  const PREVIEW_INSET = 2 * 8 + 2 * 6
  const ROTATE_ICON = 'M20 12a8 8 0 1 1-2.6-5.9M20 4v5h-5'
  const FLIP_ICON = 'M12 3v18M8 7l-5 5 5 5zM16 7l5 5-5 5z'

  let items = $state<Item[]>([])
  let selectedFile = $state(0)
  let selected = $state<number | null>(null)
  let scale = $state(1)
  let canvas = $state<ImageCanvas>()
  let stage = $state<HTMLElement>()
  let loupeCanvas = $state<HTMLCanvasElement>()
  let previewsWidth = $state(0)
  let dragStart: { x: number; y: number; path: string; pointerId: number; button: HTMLButtonElement } | null = null
  // Regions being edited, shown instead of the stored ones (index → quad);
  // `fresh` is a region being drawn.
  let draft = $state<{ quads: Map<number, Quad>; fresh: Quad | null } | null>(null)
  let clicks = $state<RipPoint[]>([])
  let loupe = $state<{ x: number; y: number; at: RipPoint } | null>(null)
  let gesture: {
    pointerId: number
    target: Element
    /** 'point' drags a corner of the region still being clicked in (`clicks`). */
    kind: 'draw' | 'move' | 'point' | number
    /** The region, or for 'point' the index in `clicks`. */
    region: number | null
    origin: RipPoint
    client: { x: number; y: number }
    /** performance.now() at the press. */
    pressed: number
    from: Quad
    /** Other regions' corners sitting on the dragged corner: they follow it. */
    linked: CornerRef[]
    moved: boolean
  } | null = null
  let source: HTMLImageElement | null = null
  const history = new History()

  const current = $derived(items[selectedFile])
  const busy = $derived(items.some((item) => item.busy))

  // ---- intake -----------------------------------------------------------------

  function add(files: FileInfo[]): void {
    for (const info of files) {
      if (info.kind !== 'image' || info.width === null || info.height === null) {
        toast(t('files.unsupported', { name: info.name, ext: info.ext }))
        continue
      }
      items.push({ info, regions: [], result: null, savedPath: null, busy: false, jobId: null })
    }
    if (items.length > 0 && selectedFile >= items.length) selectedFile = items.length - 1
  }

  onMount(() => {
    add(takePending())
    return onFiles(add)
  })

  // The loupe draws from a plain <img> of the current file.
  $effect(() => {
    const path = current?.info.path
    if (!path) return
    const img = new Image()
    img.src = ipc.fileUrl(path)
    source = img
  })

  function pickFile(i: number): void {
    selectedFile = i
    selected = null
    clicks = []
  }

  // ---- edits (all undoable) -----------------------------------------------------

  function setRegions(item: Item, next: RipRegion[], select: number | null = selected): void {
    const before = { regions: item.regions, result: item.result, savedPath: item.savedPath }
    const selectedBefore = selected
    history.execute({
      do: () => {
        item.regions = next
        item.result = null
        item.savedPath = null
        selected = select
      },
      undo: () => {
        Object.assign(item, before)
        selected = selectedBefore !== null && selectedBefore < before.regions.length ? selectedBefore : null
      },
    })
  }

  function updateRegion(item: Item, index: number, patch: Partial<RipRegion>): void {
    setRegions(item, item.regions.map((r, i) => (i === index ? { ...r, ...patch } : r)), index)
  }

  /** Automatic size of a region of this item's image (the image size sets the perspective centre). */
  function flatSize(item: Item, q: Quad): { width: number; height: number } {
    return autoSize(q, item.info.width ?? 0, item.info.height ?? 0)
  }

  function addRegion(item: Item, corners: Quad): void {
    const { width, height } = flatSize(item, corners)
    if (width < 2 || height < 2) return
    setRegions(item, [...item.regions, { corners, width: null, height: null, rotate: 0, flip: false }], item.regions.length)
  }

  function removeRegion(item: Item, index: number): void {
    setRegions(item, item.regions.filter((_, i) => i !== index), null)
  }

  function duplicateRegion(item: Item, index: number): void {
    const r = item.regions[index]
    if (!r) return
    setRegions(item, [...item.regions, { ...r, corners: moveQuadInside(r.corners, 20, 20, item.info.width ?? Infinity, item.info.height ?? Infinity) }], item.regions.length)
  }

  function turnPiece(i: number): void {
    const r = current?.regions[i]
    if (!current || !r) return
    selected = i
    updateRegion(current, i, { rotate: (r.rotate + 1) % 4 })
  }

  function flipPiece(i: number): void {
    const r = current?.regions[i]
    if (!current || !r) return
    selected = i
    updateRegion(current, i, { flip: !r.flip })
  }

  /** Size of the flat result, after its quarter turns. */
  function outSize(item: Item, r: RipRegion): { width: number; height: number } {
    const auto = flatSize(item, r.corners)
    const s = { width: r.width ?? auto.width, height: r.height ?? auto.height }
    return r.rotate % 2 === 1 ? { width: s.height, height: s.width } : s
  }

  // ---- canvas gestures -----------------------------------------------------------

  /** Picture size, for keeping corners on it. */
  function bounds(): { w: number; h: number } {
    return { w: current?.info.width ?? Infinity, h: current?.info.height ?? Infinity }
  }

  /** The pointer in picture pixels, kept on the picture. */
  function imagePoint(e: PointerEvent): RipPoint {
    const { w, h } = bounds()
    return clampPoint(canvas?.clientToImage(e.clientX, e.clientY) ?? { x: 0, y: 0 }, w, h)
  }

  function quads(item: Item): Quad[] {
    return item.regions.map((r) => r.corners)
  }

  /** Snap onto another region's corner, skipping `region` and corners in `riding`. */
  function snapped(item: Item, p: RipPoint, region: number | null, riding: CornerRef[] = []): RipPoint {
    const skip = (ref: CornerRef) =>
      ref.region === region || riding.some((r) => r.region === ref.region && r.corner === ref.corner)
    return snapPoint(quads(item), p, SNAP_PX / scale, skip)
  }

  function begin(e: PointerEvent, kind: 'draw' | 'move' | number, region: number | null): void {
    if (e.button !== 0 || !current || busy) return
    e.preventDefault()
    e.stopPropagation()
    canvas?.focus()
    const target = e.currentTarget as Element
    target.setPointerCapture(e.pointerId)
    const stored = region !== null ? current.regions[region]?.corners : undefined
    const origin = kind === 'draw' ? snapped(current, imagePoint(e), null) : imagePoint(e)
    const from = stored ?? rectQuad(origin, origin)
    if (region !== null) selected = region
    const linked =
      typeof kind === 'number' && region !== null
        ? cornersNear(quads(current), at(from, kind), 0.01, (ref) => ref.region === region)
        : []
    gesture = { pointerId: e.pointerId, target, kind, region, origin, client: { x: e.clientX, y: e.clientY }, pressed: performance.now(), from, linked, moved: false }
    draft = null
    if (typeof kind === 'number') showLoupe(e, at(from, kind))
  }

  /** Press on a corner already clicked in for a region not yet closed: it can be dragged. */
  function beginPoint(e: PointerEvent, index: number): void {
    const p = clicks[index]
    if (e.button !== 0 || !current || busy || !p) return
    e.preventDefault()
    e.stopPropagation()
    canvas?.focus()
    const target = e.currentTarget as Element
    target.setPointerCapture(e.pointerId)
    gesture = { pointerId: e.pointerId, target, kind: 'point', region: index, origin: imagePoint(e), client: { x: e.clientX, y: e.clientY }, pressed: performance.now(), from: rectQuad(p, p), linked: [], moved: false }
    draft = null
    showLoupe(e, p)
  }

  function move(e: PointerEvent): void {
    const g = gesture
    if (!g || e.pointerId !== g.pointerId || !current) return
    const held = g.kind !== 'draw' || performance.now() - g.pressed >= HOLD_MS
    if (held && Math.hypot(e.clientX - g.client.x, e.clientY - g.client.y) > 3) g.moved = true
    if (!g.moved) return
    const p = imagePoint(e)
    if (g.kind === 'draw') {
      draft = { quads: new Map(), fresh: rectQuad(g.origin, snapped(current, p, null)) }
    } else if (g.kind === 'point' && g.region !== null) {
      // Slowed down and snapped like a region's corner.
      const start = g.from[0]
      const { w, h } = bounds()
      const slow = clampPoint({ x: start.x + (p.x - g.origin.x) * CORNER_GAIN, y: start.y + (p.y - g.origin.y) * CORNER_GAIN }, w, h)
      const point = snapped(current, slow, null)
      clicks = clicks.map((c, i) => (i === g.region ? point : c))
      showLoupe(e, point)
    } else if (g.kind === 'move' && g.region !== null) {
      const { w, h } = bounds()
      draft = { quads: new Map([[g.region, moveQuadInside(g.from, p.x - g.origin.x, p.y - g.origin.y, w, h)]]), fresh: null }
    } else if (typeof g.kind === 'number' && g.region !== null) {
      // Corners riding along must not attract the corner they follow.
      const start = at(g.from, g.kind)
      const { w, h } = bounds()
      const slow = clampPoint({ x: start.x + (p.x - g.origin.x) * CORNER_GAIN, y: start.y + (p.y - g.origin.y) * CORNER_GAIN }, w, h)
      const point = snapped(current, slow, g.region, g.linked)
      const own = withCorner(g.from, g.kind, point)
      const moved = at(own, g.kind)
      const map = new Map<number, Quad>([[g.region, own]])
      for (const l of g.linked) {
        const base = map.get(l.region) ?? current.regions[l.region]?.corners
        if (base) map.set(l.region, withCorner(base, l.corner, moved))
      }
      draft = { quads: map, fresh: null }
      showLoupe(e, moved)
    }
  }

  function end(e: PointerEvent): void {
    const g = gesture
    if (!g || e.pointerId !== g.pointerId || !current) return
    gesture = null
    loupe = null
    if (g.target.hasPointerCapture(g.pointerId)) g.target.releasePointerCapture(g.pointerId)
    const shape = draft
    draft = null
    if (g.kind === 'draw') {
      if (g.moved) {
        // A drawn rectangle; one too small is a slip, not a region.
        const q = shape?.fresh
        if (q && Math.min(Math.abs(q[1].x - q[0].x), Math.abs(q[3].y - q[0].y)) * scale >= MIN_RECT_PX) {
          clicks = []
          addRegion(current, q)
        }
      } else {
        // A click: the next corner of a four-click region (snapped in begin).
        clicks = [...clicks, g.origin]
        if (clicks.length === 4) {
          addRegion(current, clicks as Quad)
          clicks = []
        }
      }
    } else if (typeof g.kind === 'number' && !g.moved) {
      // A click (no drag) on an existing corner places the next corner of a
      // four-click region exactly there: boxes share corners this way.
      clicks = [...clicks, { ...at(g.from, g.kind) }]
      if (clicks.length === 4) {
        addRegion(current, clicks as Quad)
        clicks = []
      }
    } else if (g.moved && shape && shape.quads.size > 0) {
      const next = current.regions.map((r, i) => {
        const q = shape.quads.get(i)
        return q ? { ...r, corners: q } : r
      })
      setRegions(current, next, g.region)
    }
  }

  function showLoupe(e: PointerEvent, point: RipPoint): void {
    if (!stage) return
    const rect = stage.getBoundingClientRect()
    let x = e.clientX - rect.left + 24
    let y = e.clientY - rect.top + 24
    if (x + LOUPE > rect.width) x -= LOUPE + 48
    if (y + LOUPE > rect.height) y -= LOUPE + 48
    loupe = { x, y, at: point }
  }

  // Pixels around the dragged corner, ×4, with a pixel grid and crosshair.
  $effect(() => {
    const l = loupe
    const ctx = loupeCanvas?.getContext('2d')
    if (!l || !ctx || !source?.complete) return
    const span = LOUPE / ZOOM
    ctx.imageSmoothingEnabled = false
    ctx.clearRect(0, 0, LOUPE, LOUPE)
    const sx = Math.floor(l.at.x - span / 2)
    const sy = Math.floor(l.at.y - span / 2)
    ctx.drawImage(source, sx, sy, span, span, 0, 0, LOUPE, LOUPE)
    const style = getComputedStyle(loupeCanvas!)
    ctx.strokeStyle = style.getPropertyValue('--overlay-1') || 'rgba(255,255,255,0.15)'
    ctx.lineWidth = 1
    ctx.beginPath()
    for (let i = 0; i <= span; i++) {
      ctx.moveTo(i * ZOOM + 0.5, 0)
      ctx.lineTo(i * ZOOM + 0.5, LOUPE)
      ctx.moveTo(0, i * ZOOM + 0.5)
      ctx.lineTo(LOUPE, i * ZOOM + 0.5)
    }
    ctx.stroke()
    const cx = (l.at.x - sx) * ZOOM
    const cy = (l.at.y - sy) * ZOOM
    ctx.strokeStyle = style.getPropertyValue('--accent') || '#7aa2ff'
    ctx.beginPath()
    ctx.moveTo(cx, 0)
    ctx.lineTo(cx, LOUPE)
    ctx.moveTo(0, cy)
    ctx.lineTo(LOUPE, cy)
    ctx.stroke()
  })

  function onCanvasKey(e: KeyboardEvent): void {
    if (e.key !== 'Escape') return
    // Esc cancels a half-placed region, then clears the selection; only an
    // idle canvas lets it through to "back".
    if (clicks.length > 0) clicks = []
    else if (selected !== null) selected = null
    else return
    e.preventDefault()
    e.stopPropagation()
  }

  /** What the canvas and preview show for region `i`: its draft while edited. */
  function shown(item: Item, i: number): Quad {
    return draft?.quads.get(i) ?? item.regions[i]?.corners ?? rectQuad({ x: 0, y: 0 }, { x: 0, y: 0 })
  }

  function hit(e: PointerEvent): void {
    // Clicks on the canvas background go to the topmost region under them.
    if (!current) return
    const p = imagePoint(e)
    for (let i = current.regions.length - 1; i >= 0; i--) {
      const r = current.regions[i]
      if (r && insideQuad(r.corners, p)) {
        begin(e, 'move', i)
        return
      }
    }
    begin(e, 'draw', null)
  }

  // ---- live preview ---------------------------------------------------------------

  function preview(item: Item, i: number) {
    const r = item.regions[i]!
    const q = shown(item, i)
    const flat = flatSize(item, q)
    const w = r.width ?? flat.width
    const h = r.height ?? flat.height
    const turned = r.rotate % 2 === 1
    const fit = Math.max(40, Math.floor(previewsWidth) - PREVIEW_INSET)
    const k = Math.min(fit / (turned ? h : w), 220 / (turned ? w : h))
    return {
      boxW: (turned ? h : w) * k,
      boxH: (turned ? w : h) * k,
      w: w * k,
      h: h * k,
      matrix: flattenTransform(q, w * k, h * k),
      // centred on the box by hand: a grid cell narrower than the unturned piece
      // pushed a quarter-turned piece out of view
      turn: `translate(-50%, -50%) rotate(${(r.rotate % 4) * 90}deg) scaleX(${r.flip ? -1 : 1})`,
    }
  }

  // ---- RIP: render in Rust, then save like Ctrl+S -----------------------------------

  async function rip(item: Item): Promise<void> {
    if (busy || item.regions.length === 0) return
    item.busy = true
    const jobId = ipc.newJobId('texture-ripper')
    item.jobId = jobId
    try {
      const result = await ipc.textureRip(jobId, item.info.path, { regions: item.regions })
      item.result = result
      await saveItem(item)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    } finally {
      item.busy = false
      item.jobId = null
    }
  }

  async function saveItem(item: Item): Promise<void> {
    const result = item.result
    if (!result) return
    const args = {
      staged: result.path,
      source: item.info.path,
      tool: 'texture-ripper' as const,
      width: result.width,
      height: result.height,
      overwrite: false,
    }
    try {
      let outcome = await ipc.saveResult(args)
      if (outcome.kind === 'exists') {
        const yes = await confirm(t('result.exists', { path: outcome.path }), { kind: 'warning', okLabel: t('action.overwrite') })
        if (!yes) return
        outcome = await ipc.saveResult({ ...args, overwrite: true })
      }
      item.savedPath = outcome.path
      toastSaved(outcome.path)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function saveAs(item: Item): Promise<void> {
    if (!item.result || item.busy) return
    const result = item.result
    const name = item.info.name.replace(/\.[^.]+$/, '') + '.png'
    const dest = await save({ defaultPath: name, filters: [{ name: 'PNG', extensions: ['png'] }] })
    if (!dest) return
    try {
      const path = await ipc.saveResultTo(result.path, dest)
      item.savedPath = path
      toastSaved(path)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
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

  async function showInFolder(path: string): Promise<void> {
    try {
      await revealItemInDir(path)
    } catch {
      toast(t('error.revealFile'))
    }
  }

  // Dragging the result out to Explorer or another program, as in Compress.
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
    const item = current
    const action = actionFor(e)
    const plain = !e.ctrlKey && !e.altKey && !e.metaKey
    if (item && !busy && selected !== null) {
      const index = selected
      const r = item.regions[index]
      if (e.key === 'Delete' || e.key === 'Backspace') removeRegion(item, index)
      else if ((e.ctrlKey || e.metaKey) && e.code === 'KeyD') duplicateRegion(item, index)
      else if (plain && e.code === 'KeyR' && r) updateRegion(item, index, { rotate: (r.rotate + 1) % 4 })
      else if (plain && e.code === 'KeyF' && r) updateRegion(item, index, { flip: !r.flip })
      else if (plain && e.code === 'KeyA' && r) updateRegion(item, index, { width: null, height: null })
      else return keyAction(e, item, action)
      e.preventDefault()
      return
    }
    keyAction(e, item, action)
  }

  function keyAction(e: KeyboardEvent, item: Item | undefined, action: ReturnType<typeof actionFor>): void {
    if (item && e.key === 'Enter' && !e.ctrlKey && !e.altKey) {
      void rip(item)
      e.preventDefault()
      return
    }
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
    selected = null
    if (selectedFile >= items.length) selectedFile = Math.max(0, items.length - 1)
  }

</script>

<svelte:window onkeydowncapture={onKey} onpointermove={moveDrag} onpointerup={(e) => stopDrag(e.pointerId)} onpointercancel={(e) => stopDrag(e.pointerId)} />

<div class="tool">
  <!-- queue -->
  <aside class="files well beam-r">
    {#each items as item, i (item.info.path + i)}
      <div class="file" class:active={i === selectedFile}>
        <button class="pick" disabled={busy} onclick={() => pickFile(i)}>
          <img src={ipc.fileUrl(item.info.path)} alt="" />
          <span class="meta">
            <span class="fname">{item.info.name}</span>
            <span class="muted small">{t('rip.regionCount', { count: item.regions.length })}</span>
          </span>
        </button>
        <button class="btn ghost x" title={t('files.remove')} disabled={busy} onclick={() => removeItem(i)}>×</button>
      </div>
    {/each}
    {#if items.length > 0}<AddFilesButton />{/if}
  </aside>

  <!-- canvas -->
  <main class="stage well" bind:this={stage}>
    {#if !current}
      <div class="empty"><EmptyIntake /></div>
    {:else}
      {#key current.info.path}
        <ImageCanvas
          bind:this={canvas}
          bind:scale
          padding={24}
          path={current.info.path}
          width={current.info.width ?? 1}
          height={current.info.height ?? 1}
          onCanvasKeydown={onCanvasKey}
        >
          <svg
            class="overlay"
            viewBox="0 0 {current.info.width} {current.info.height}"
            style:--line="{1.5 / scale}px"
            role="presentation"
            onpointerdown={hit}
            onpointermove={move}
            onpointerup={end}
            onpointercancel={end}
          >
            {#each current.regions as _, i (i)}
              {@const q = shown(current, i)}
              <polygon class="region" class:selected={i === selected} points={polygonPoints(q)} />
              <text class="label" x={q[0].x} y={q[0].y} dx={6 / scale} dy={16 / scale} font-size={13 / scale}>{i + 1}</text>
            {/each}
            <!-- Corners of every region: shared ones are grabbed once and move together. -->
            {#each current.regions as _, i (i)}
              {@const q = shown(current, i)}
              {#each q as corner, c (c)}
                <circle
                  class="corner"
                  class:active={i === selected}
                  role="button"
                  tabindex="-1"
                  aria-label={t('rip.corner', { n: c + 1 })}
                  cx={corner.x}
                  cy={corner.y}
                  r={(i === selected ? 6 : 4) / scale}
                  onpointerdown={(e) => begin(e, c, i)}
                  onpointermove={move}
                  onpointerup={end}
                  onpointercancel={end}
                />
              {/each}
            {/each}
            {#if draft?.fresh}
              <polygon class="region selected" points={polygonPoints(draft.fresh)} />
            {/if}
            {#if clicks.length > 0}
              <polyline class="pending" points={polygonPoints(clicks)} />
              {#each clicks as p, c (c)}
                <circle
                  class="corner active"
                  role="button"
                  tabindex="-1"
                  aria-label={t('rip.corner', { n: c + 1 })}
                  cx={p.x}
                  cy={p.y}
                  r={5 / scale}
                  onpointerdown={(e) => beginPoint(e, c)}
                  onpointermove={move}
                  onpointerup={end}
                  onpointercancel={end}
                />
              {/each}
            {/if}
          </svg>
        </ImageCanvas>
      {/key}
      {#if loupe}
        <canvas class="loupe" bind:this={loupeCanvas} width={LOUPE} height={LOUPE} style:left="{loupe.x}px" style:top="{loupe.y}px"></canvas>
      {/if}
    {/if}
  </main>

  <!-- live preview + RIP -->
  <aside class="side plate rusted beam-l">
    <div class="previews well" bind:clientWidth={previewsWidth}>
      {#if current && current.regions.length > 0}
        {#each current.regions as r, i (i)}
          {@const v = preview(current, i)}
          {@const size = outSize(current, r)}
          <div class="piece" class:selected={i === selected}>
            <!-- turn and flip by click, the same as R and F; centred above the
                 piece, so a turn that changes its width leaves them in place -->
            <span class="piece-tools">
              <button class="btn primary tiny" title={t('rip.rotate')} aria-label={t('rip.rotate')} disabled={busy} onclick={() => turnPiece(i)}><Icon d={ROTATE_ICON} size={14} /></button>
              <button class="btn primary tiny" class:on={r.flip} title={t('rip.flip')} aria-label={t('rip.flip')} aria-pressed={r.flip} disabled={busy} onclick={() => flipPiece(i)}><Icon d={FLIP_ICON} size={14} /></button>
            </span>
            <button class="piece-pick" onclick={() => (selected = i)} title={`#${i + 1} · ${size.width} × ${size.height}`}>
              <span class="box" style:width="{v.boxW}px" style:height="{v.boxH}px">
                <span class="turn" style:width="{v.w}px" style:height="{v.h}px" style:transform={v.turn}>
                  {#if v.matrix}
                    <img
                      src={ipc.fileUrl(current.info.path)}
                      alt=""
                      draggable="false"
                      style:width="{current.info.width}px"
                      style:height="{current.info.height}px"
                      style:transform={v.matrix}
                    />
                  {/if}
                </span>
              </span>
              <span class="caption small">#{i + 1} · {size.width} × {size.height}</span>
            </button>
          </div>
        {/each}
      {:else if current}
        <p class="muted small">{t('rip.empty')}</p>
      {/if}
    </div>
    <p class="muted small hint">{t('rip.hint')}</p>
    <button class="rip btn primary" class:done={!!current?.result} disabled={!current || busy || current.regions.length === 0} onclick={() => current && rip(current)}>
      {#if busy}<SawSpinner size={16} spill={8} throwAngle={205} />{/if}
      {busy ? t('rip.ripping') : t('rip.run')}
    </button>
    {#if current?.result}
      <div class="actions">
        {#if current.savedPath}
          <button class="btn" onclick={() => showInFolder(current.savedPath!)}>{t('action.showInFolder')}</button>
        {/if}
        <button class="btn" disabled={current.busy} onclick={() => copy(current)} title="Ctrl+C">{t('action.copy')}</button>
        <button class="btn drag-file" disabled={current.busy} onpointerdown={(e) => startDrag(e, current.result!.path)} onlostpointercapture={(e) => stopDrag(e.pointerId)}>{t('action.dragFile')}</button>
        <button class="btn" disabled={current.busy} onclick={() => saveAs(current)} title="Ctrl+Shift+S">{t('action.saveAs')}</button>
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
    background: var(--well-0);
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
    margin: 0;
  }

  .overlay {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    overflow: visible;
    cursor: crosshair;
  }

  .region {
    fill: var(--accent-soft);
    stroke: var(--accent);
    stroke-width: var(--line);
    stroke-linejoin: round;
    cursor: move;
  }

  .region.selected {
    fill: none;
    stroke-width: calc(var(--line) * 1.5);
  }

  .pending {
    fill: none;
    stroke: var(--accent);
    stroke-width: var(--line);
    stroke-dasharray: calc(var(--line) * 4);
  }

  .label {
    fill: var(--text-bright);
    paint-order: stroke;
    stroke: var(--scrim-2);
    stroke-width: var(--line);
    pointer-events: none;
    user-select: none;
  }

  .corner {
    fill: var(--accent-soft);
    stroke: var(--accent);
    stroke-width: var(--line);
    cursor: grab;
  }

  .corner.active {
    fill: var(--accent);
    stroke: var(--bg-0);
  }

  .loupe {
    position: absolute;
    width: 120px;
    height: 120px;
    background: var(--well-0);
    box-shadow: var(--sunken), 0 0 0 1px var(--hazard);
    pointer-events: none;
  }

  .side {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-height: 0;
    /* clear of the rust that creeps in from the plate's edge */
    padding: 24px 20px 20px;
  }

  .previews {
    display: flex;
    flex: 1;
    flex-direction: column;
    align-items: center;
    gap: 14px;
    min-height: 0;
    overflow: hidden auto;
    /* the scroll bar's room is kept, so its coming and going never resizes the previews */
    scrollbar-gutter: stable;
    padding: 8px;
  }

  .piece {
    display: flex;
    flex: none;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    padding: 6px;
    border: 0;
  }

  .piece-tools {
    display: flex;
    gap: 4px;
  }

  .piece-tools .btn.tiny {
    width: 22px;
    height: 22px;
    padding: 0;
  }

  /* a yellow key stays yellow when on: it sinks instead */
  .piece-tools .btn.on {
    box-shadow: var(--pressed), 0 0 0 1px var(--steel-0);
  }

  .piece-pick {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    padding: 0;
    border: 0;
    background: none;
    color: inherit;
    cursor: pointer;
  }

  .piece.selected {
    background: var(--well-3);
    box-shadow: inset 3px 0 0 var(--hazard);
  }

  .box {
    position: relative;
    display: block;
    overflow: hidden;
    background-color: var(--surface-2);
    background-image:
      linear-gradient(45deg, var(--overlay-1) 25%, transparent 25%, transparent 75%, var(--overlay-1) 75%),
      linear-gradient(45deg, var(--overlay-1) 25%, transparent 25%, transparent 75%, var(--overlay-1) 75%);
    background-size: 12px 12px;
    background-position: 0 0, 6px 6px;
  }

  .turn {
    position: absolute;
    top: 50%;
    left: 50%;
    overflow: hidden;
  }

  .turn img {
    position: absolute;
    top: 0;
    left: 0;
    max-width: none;
    transform-origin: 0 0;
    pointer-events: none;
    user-select: none;
  }

  .caption {
    font-variant-numeric: tabular-nums;
  }

  .small {
    margin: 0;
    font-size: var(--fs-sm);
  }

  .hint {
    flex: none;
  }

  .rip {
    flex: none;
    height: 96px;
    font-size: 2rem;
    letter-spacing: 0.12em;
    transition:
      height var(--dur-fast) var(--ease-out),
      font-size var(--dur-fast) var(--ease-out);
  }

  /* ripped: the key gives room to what can be done with the result */
  .rip.done {
    height: 48px;
    font-size: 1.25rem;
  }

  .actions {
    display: flex;
    flex: none;
    flex-direction: column;
    gap: 6px;
  }

  .drag-file {
    cursor: grab;
  }
</style>

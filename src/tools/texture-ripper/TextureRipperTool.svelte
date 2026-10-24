<!--
  Texture Ripper (docs/tools/texture-ripper.md): quads over a photo become
  flat rectangles; several regions export as one PNG with transparent gaps.

    file queue (left) · canvas with regions + loupe (center) · regions + export (right)

  Add a region by dragging a rectangle or by clicking its four corners in
  order (TL, TR, BR, BL). Corners move freely (perspective); Shift keeps the
  quad a rectangle. Every change to the regions is one undo step.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { ask, save } from '@tauri-apps/plugin-dialog'
  import { revealItemInDir } from '@tauri-apps/plugin-opener'

  import ImageCanvas from '../../lib/components/ImageCanvas.svelte'
  import JobProgress from '../../lib/components/JobProgress.svelte'
  import { History } from '../../lib/history'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { actionFor, isEditable } from '../../lib/keys'
  import { formatBytes } from '../../lib/format'
  import { app, onFiles, takePending, toast } from '../../lib/stores/app.svelte'
  import type { FileInfo, MoryError, RipPoint, RipRegion, StagedResult } from '../../lib/types'
  import { at, autoSize, insideQuad, moveQuad, polygonPoints, rectCorner, rectQuad, withCorner, type Quad } from './quad'

  interface Item {
    info: FileInfo
    regions: RipRegion[]
    result: StagedResult | null
    savedPath: string | null
    error: MoryError | null
    busy: boolean
    cancelling: boolean
    jobId: string | null
    progress: number
  }

  const LOUPE = 120 // px on screen
  const ZOOM = 4

  let items = $state<Item[]>([])
  let selectedFile = $state(0)
  let selected = $state<number | null>(null)
  let lockRatio = $state(false)
  let scale = $state(1)
  let canvas = $state<ImageCanvas>()
  let stage = $state<HTMLElement>()
  let loupeCanvas = $state<HTMLCanvasElement>()
  // A region being drawn or edited, shown instead of the stored one.
  let draft = $state<{ index: number | null; corners: Quad } | null>(null)
  let clicks = $state<RipPoint[]>([])
  let loupe = $state<{ x: number; y: number; at: RipPoint } | null>(null)
  let gesture: {
    pointerId: number
    target: Element
    kind: 'draw' | 'move' | number
    origin: RipPoint
    client: { x: number; y: number }
    from: Quad
    moved: boolean
  } | null = null
  let source: HTMLImageElement | null = null
  let dragStart: { x: number; y: number; path: string; pointerId: number; button: HTMLButtonElement } | null = null
  const cancelledJobIds = new Set<string>()
  const history = new History()

  const current = $derived(items[selectedFile])
  const busy = $derived(items.some((item) => item.busy))
  const region = $derived(current && selected !== null ? current.regions[selected] : undefined)

  // ---- intake -----------------------------------------------------------------

  function add(files: FileInfo[]): void {
    for (const info of files) {
      if (info.kind !== 'image' || info.width === null || info.height === null) {
        toast(t('files.unsupported', { name: info.name, ext: info.ext }))
        continue
      }
      items.push({
        info,
        regions: [],
        result: null,
        savedPath: null,
        error: null,
        busy: false,
        cancelling: false,
        jobId: null,
        progress: 0,
      })
    }
    if (items.length > 0 && selectedFile >= items.length) selectedFile = items.length - 1
  }

  onMount(() => {
    add(takePending())
    const offFiles = onFiles(add)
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
    const before = { regions: item.regions, result: item.result, savedPath: item.savedPath, error: item.error }
    const selectedBefore = selected
    history.execute({
      do: () => {
        item.regions = next
        item.result = null
        item.savedPath = null
        item.error = null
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

  function addRegion(item: Item, corners: Quad): void {
    const { width, height } = autoSize(corners)
    if (width < 2 || height < 2) return
    setRegions(item, [...item.regions, { corners, width: null, height: null, rotate: 0, flip: false }], item.regions.length)
  }

  function removeRegion(item: Item, index: number): void {
    setRegions(item, item.regions.filter((_, i) => i !== index), null)
  }

  function duplicateRegion(item: Item, index: number): void {
    const r = item.regions[index]
    if (!r) return
    setRegions(item, [...item.regions, { ...r, corners: moveQuad(r.corners, 20, 20) }], item.regions.length)
  }

  function sizeOf(r: RipRegion): { width: number; height: number } {
    const auto = autoSize(r.corners)
    return { width: r.width ?? auto.width, height: r.height ?? auto.height }
  }

  /** Size after the quarter turns, as the result will be. */
  function outSize(r: RipRegion): { width: number; height: number } {
    const s = sizeOf(r)
    return r.rotate % 2 === 1 ? { width: s.height, height: s.width } : s
  }

  function setAuto(item: Item, index: number, auto: boolean): void {
    const r = item.regions[index]
    if (!r) return
    const s = sizeOf(r)
    updateRegion(item, index, auto ? { width: null, height: null } : { width: s.width, height: s.height })
  }

  function setSide(item: Item, index: number, side: 'width' | 'height', value: number): void {
    const r = item.regions[index]
    if (!r || !Number.isFinite(value) || value < 1) return
    const s = sizeOf(r)
    const v = Math.min(16384, Math.round(value))
    const patch = side === 'width' ? { width: v, height: s.height } : { width: s.width, height: v }
    if (lockRatio) {
      if (side === 'width') patch.height = Math.max(1, Math.round((v * s.height) / s.width))
      else patch.width = Math.max(1, Math.round((v * s.width) / s.height))
    }
    updateRegion(item, index, patch)
  }

  // ---- canvas gestures -----------------------------------------------------------

  function imagePoint(e: PointerEvent): RipPoint {
    return canvas?.clientToImage(e.clientX, e.clientY) ?? { x: 0, y: 0 }
  }

  function begin(e: PointerEvent, kind: 'draw' | 'move' | number, index: number | null): void {
    if (e.button !== 0 || !current || busy) return
    e.preventDefault()
    e.stopPropagation()
    canvas?.focus()
    const target = e.currentTarget as Element
    target.setPointerCapture(e.pointerId)
    const from = (index !== null ? current.regions[index]?.corners : undefined) ?? rectQuad(imagePoint(e), imagePoint(e))
    if (index !== null) selected = index
    gesture = { pointerId: e.pointerId, target, kind, origin: imagePoint(e), client: { x: e.clientX, y: e.clientY }, from, moved: false }
    draft = kind === 'draw' ? null : { index, corners: from }
    if (typeof kind === 'number') showLoupe(e, at(from, kind))
  }

  function move(e: PointerEvent): void {
    if (!gesture || e.pointerId !== gesture.pointerId || !current) return
    if (Math.hypot(e.clientX - gesture.client.x, e.clientY - gesture.client.y) > 3) gesture.moved = true
    if (!gesture.moved) return
    const p = imagePoint(e)
    if (gesture.kind === 'draw') {
      draft = { index: null, corners: rectQuad(gesture.origin, p) }
    } else if (gesture.kind === 'move') {
      draft = { index: draft?.index ?? null, corners: moveQuad(gesture.from, p.x - gesture.origin.x, p.y - gesture.origin.y) }
    } else {
      const corners = e.shiftKey ? rectCorner(gesture.from, gesture.kind, p) : withCorner(gesture.from, gesture.kind, p)
      draft = { index: draft?.index ?? null, corners }
      showLoupe(e, at(corners, gesture.kind))
    }
  }

  function end(e: PointerEvent): void {
    if (!gesture || e.pointerId !== gesture.pointerId || !current) return
    const { target, pointerId, kind, moved, origin } = gesture
    gesture = null
    loupe = null
    if (target.hasPointerCapture(pointerId)) target.releasePointerCapture(pointerId)
    const shape = draft
    draft = null
    if (kind === 'draw') {
      if (moved && shape) {
        clicks = []
        addRegion(current, shape.corners)
      } else {
        // A click: the next corner of a four-click region.
        clicks = [...clicks, origin]
        if (clicks.length === 4) {
          addRegion(current, clicks as Quad)
          clicks = []
        }
      }
    } else if (moved && shape && shape.index !== null) {
      updateRegion(current, shape.index, { corners: shape.corners })
    }
  }

  function showLoupe(e: PointerEvent, at: RipPoint): void {
    if (!stage) return
    const rect = stage.getBoundingClientRect()
    let x = e.clientX - rect.left + 24
    let y = e.clientY - rect.top + 24
    if (x + LOUPE > rect.width) x -= LOUPE + 48
    if (y + LOUPE > rect.height) y -= LOUPE + 48
    loupe = { x, y, at }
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

  // ---- running ----------------------------------------------------------------

  async function run(item: Item): Promise<void> {
    if (busy || item.regions.length === 0) return
    item.busy = true
    item.cancelling = false
    item.error = null
    item.savedPath = null
    item.progress = 0
    const jobId = ipc.newJobId('texture-ripper')
    item.jobId = jobId
    try {
      const result = await ipc.textureRip(jobId, item.info.path, { regions: item.regions })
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

  function cancelJob(): void {
    for (const item of items) {
      if (!item.busy || !item.jobId || item.cancelling) continue
      item.cancelling = true
      cancelledJobIds.add(item.jobId)
      ipc.cancelJob(item.jobId).catch((error) => toast(errorText(ipc.asMoryError(error))))
    }
  }

  // ---- saving (same flow as Crop & Stretch) ---------------------------------------

  function isCurrentResult(item: Item, result: StagedResult): boolean {
    return items.includes(item) && !item.busy && item.result === result
  }

  async function saveItem(item: Item, quiet = false): Promise<string | null> {
    if (!item.result || item.busy) return null
    const result = item.result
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
    const name = item.info.name.replace(/\.[^.]+$/, '') + '.png'
    const dest = await save({ defaultPath: name, filters: [{ name: 'PNG', extensions: ['png'] }] })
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
    if (item && !busy && selected !== null && (e.key === 'Delete' || e.key === 'Backspace')) {
      removeRegion(item, selected)
      e.preventDefault()
      return
    }
    if (item && !busy && selected !== null && (e.ctrlKey || e.metaKey) && e.code === 'KeyD') {
      duplicateRegion(item, selected)
      e.preventDefault()
      return
    }
    if (item && e.key === 'Enter' && !e.ctrlKey && !e.altKey) {
      void run(item)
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
    selected = null
    if (selectedFile >= items.length) selectedFile = Math.max(0, items.length - 1)
  }

  /** What the canvas shows for region `i`: its draft while being edited. */
  function shown(item: Item, i: number): Quad {
    if (draft && draft.index === i) return draft.corners
    return item.regions[i]?.corners ?? rectQuad({ x: 0, y: 0 }, { x: 0, y: 0 })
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
</script>

<svelte:window onkeydowncapture={onKey} onpointermove={moveDrag} onpointerup={(e) => stopDrag(e.pointerId)} onpointercancel={(e) => stopDrag(e.pointerId)} />

<div class="tool">
  <!-- queue -->
  <aside class="files">
    {#each items as item, i (item.info.path + i)}
      <div class="file" class:active={i === selectedFile}>
        <button class="pick" disabled={busy} onclick={() => pickFile(i)}>
          <img src={ipc.fileUrl(item.info.path)} alt="" />
          <span class="meta">
            <span class="fname">{item.info.name}</span>
            <span class="muted small">{t('rip.regionCount', { count: item.regions.length })}</span>
          </span>
          {#if item.busy}<span class="bar" style="--p: {item.progress * 100}%"></span>{/if}
        </button>
        <button class="btn ghost x" title={t('files.remove')} disabled={busy} onclick={() => removeItem(i)}>×</button>
      </div>
    {/each}
  </aside>

  <!-- canvas -->
  <main class="stage" bind:this={stage}>
    {#if !current}
      <p class="empty muted">{t('files.empty')}</p>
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
              {#if i === selected}
                {#each q as corner, c (c)}
                  <circle
                    class="corner"
                    role="button"
                    tabindex="-1"
                    aria-label={t('rip.corner', { n: c + 1 })}
                    cx={corner.x}
                    cy={corner.y}
                    r={6 / scale}
                    onpointerdown={(e) => begin(e, c, i)}
                    onpointermove={move}
                    onpointerup={end}
                    onpointercancel={end}
                  />
                {/each}
              {/if}
            {/each}
            {#if draft && draft.index === null}
              <polygon class="region selected" points={polygonPoints(draft.corners)} />
            {/if}
            {#if clicks.length > 0}
              <polyline class="pending" points={polygonPoints(clicks)} />
              {#each clicks as p, c (c)}
                <circle class="corner" cx={p.x} cy={p.y} r={5 / scale} />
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

  <!-- regions + export -->
  <aside class="panel">
    {#if current}
      <p class="muted small">{t('crop.original', { w: current.info.width ?? 0, h: current.info.height ?? 0 })}</p>

      {#if current.regions.length === 0}
        <p class="muted small">{t('rip.empty')}</p>
      {:else}
        <div class="regions">
          {#each current.regions as r, i (i)}
            {@const s = outSize(r)}
            <button class="btn region-btn" class:primary={i === selected} disabled={busy} onclick={() => (selected = i)}>
              #{i + 1} · {s.width} × {s.height}
            </button>
          {/each}
        </div>
      {/if}

      {#if region && selected !== null}
        {@const s = sizeOf(region)}
        {@const index = selected}
        <fieldset>
          <legend>{t('rip.region', { n: index + 1 })}</legend>
          <label class="check">
            <input type="checkbox" checked={region.width === null} disabled={busy} onchange={(e) => setAuto(current, index, e.currentTarget.checked)} />
            {t('rip.autoSize')}
          </label>
          <div class="row">
            {#each ['width', 'height'] as const as side (side)}
              <label>
                <span class="label">{t(`crop.${side}`)}</span>
                <input
                  class="field"
                  type="number"
                  min="1"
                  max="16384"
                  disabled={busy || region.width === null}
                  value={s[side]}
                  onchange={(e) => {
                    setSide(current, index, side, e.currentTarget.valueAsNumber)
                    const updated = current.regions[index]
                    if (updated) e.currentTarget.value = String(sizeOf(updated)[side])
                  }}
                />
              </label>
            {/each}
          </div>
          <label class="check">
            <input type="checkbox" bind:checked={lockRatio} disabled={region.width === null} />
            {t('rip.lockRatio')}
          </label>
          <div class="row">
            <button class="btn" disabled={busy} onclick={() => updateRegion(current, index, { rotate: (region.rotate + 1) % 4 })}>{t('rip.rotate')}</button>
            <button class="btn" class:primary={region.flip} disabled={busy} onclick={() => updateRegion(current, index, { flip: !region.flip })}>{t('rip.flip')}</button>
            <button class="btn" title={t('rip.duplicateTip')} disabled={busy} onclick={() => duplicateRegion(current, index)}>{t('rip.duplicate')}</button>
            <button class="btn" title={t('rip.deleteTip')} disabled={busy} onclick={() => removeRegion(current, index)}>{t('rip.delete')}</button>
          </div>
        </fieldset>
      {/if}

      <p class="muted small">{t('rip.hint')}</p>

      <button class="btn primary" title={t('rip.runTip')} disabled={busy || current.regions.length === 0} onclick={() => run(current)}>
        {t('rip.run')}
      </button>

      {#if current.busy}
        <JobProgress fileName={current.info.name} fraction={current.progress} cancelling={current.cancelling} onCancel={cancelJob} />
      {/if}

      {#if current.error}
        <p class="error-text small">{errorText(current.error)}</p>
      {/if}

      {#if current.result}
        <div class="result">
          <img class="thumb" src={ipc.fileUrl(current.result.path)} alt="" />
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
    fill: var(--accent);
    stroke: var(--bg-0);
    stroke-width: var(--line);
    cursor: grab;
  }

  .loupe {
    position: absolute;
    width: 120px;
    height: 120px;
    border: 1px solid var(--accent);
    border-radius: var(--r-md);
    background: var(--bg-0);
    box-shadow: 0 0 0 1px var(--scrim-1);
    pointer-events: none;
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

  .regions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .region-btn {
    font-variant-numeric: tabular-nums;
  }

  fieldset {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 0;
    padding: 10px;
    border: 1px solid var(--border-1);
    border-radius: var(--r-md);
  }

  legend {
    padding: 0 4px;
    font-size: var(--fs-sm);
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

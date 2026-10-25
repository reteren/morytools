<!--
  Remove background (docs/tools/remove-background.md): the model makes a mask,
  the pixels stay the original's.

    file list (left) · zoomable before/after with the brush (center) · options (right)

  Per file: the mask is computed once per model (seconds; the first run also
  loads the model), every other change (edges, brush, background, trim) only
  re-renders over that mask. Brush strokes show as a tint until the render
  that includes them arrives. Needs the onnxruntime pack and one model pack.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { ask, open, save } from '@tauri-apps/plugin-dialog'
  import { revealItemInDir } from '@tauri-apps/plugin-opener'

  import CompareCanvas from '../../lib/components/CompareCanvas.svelte'
  import EmptyIntake from '../../lib/components/EmptyIntake.svelte'
  import JobProgress from '../../lib/components/JobProgress.svelte'
  import PackCard from '../../lib/components/PackCard.svelte'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { actionFor, isEditable } from '../../lib/keys'
  import { formatBytes } from '../../lib/format'
  import { app, onFiles, takePending, toast } from '../../lib/stores/app.svelte'
  import type { FileInfo, MoryError, NobgBackground, NobgMask, NobgParams, NobgResult, NobgStroke } from '../../lib/types'

  interface Item {
    info: FileInfo
    mask: NobgMask | null
    maskModel: string | null
    result: NobgResult | null
    /** The strokes `result` was rendered with (same objects as in `strokes`). */
    rendered: NobgStroke[]
    strokes: NobgStroke[]
    redo: NobgStroke[]
    savedPath: string | null
    error: MoryError | null
    stage: 'mask' | 'render' | null
    cancelling: boolean
    jobId: string | null
    progress: number
    /** Bumped by every render request; older answers are dropped. */
    gen: number
  }

  type Brush = 'pan' | 'keep' | 'remove'
  type BgKind = NobgBackground['kind']

  const MODELS = ['birefnet', 'birefnet-lite', 'isnet'] as const
  const BG_KINDS: BgKind[] = ['transparent', 'color', 'image', 'mask']
  /** Longest side of the brush preview layer; strokes are kept in source pixels. */
  const PAINT_MAX = 2048

  let items = $state<Item[]>([])
  let selected = $state(0)
  let runtimeReady = $state<boolean | null>(null)
  let installed = $state<string[]>([])
  let model = $state<string>('birefnet')
  let edge = $state(0)
  let decontaminate = $state(true)
  let bgKind = $state<BgKind>('transparent')
  let bgColor = $state('#ffffff')
  let bgImage = $state<string | null>(null)
  let trim = $state(false)
  let brush = $state<Brush>('pan')
  /** Screen pixels; turned into source pixels when a stroke starts. */
  let brushSize = $state(40)
  let hardness = $state(50)
  let scale = $state(1)
  let compare: CompareCanvas | undefined = $state()
  let paint: HTMLCanvasElement | undefined = $state()
  let cursor = $state<{ x: number; y: number } | null>(null)
  let active: { stroke: NobgStroke; pointerId: number } | null = null
  let batchCancelled = false
  let renderTimer: ReturnType<typeof setTimeout> | undefined
  let dragStart: { x: number; y: number; path: string; pointerId: number; button: HTMLButtonElement } | null = null

  const current = $derived(items[selected])
  const ready = $derived(runtimeReady === true && installed.length > 0)
  const activeJob = $derived(items.find((item) => item.stage !== null))
  const busy = $derived(activeJob !== undefined)
  const paintScale = $derived(current ? Math.min(1, PAINT_MAX / Math.max(current.info.width ?? 1, current.info.height ?? 1)) : 1)
  const afterRect = $derived(
    current?.result && (current.result.x !== 0 || current.result.y !== 0 || current.result.width !== current.info.width || current.result.height !== current.info.height)
      ? { x: current.result.x, y: current.result.y, width: current.result.width ?? 0, height: current.result.height ?? 0 }
      : null,
  )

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
        maskModel: null,
        result: null,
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
      runtimeReady = !!packs.find((p) => p.id === 'onnxruntime')?.installed
      installed = MODELS.filter((id) => packs.find((p) => p.id === id)?.installed)
      if (installed.length > 0 && !installed.includes(model)) model = installed[0]!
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
      cancelJobs()
      stopDrag()
      offFiles()
      progress.then((un) => un())
    }
  })

  // The selected file gets its mask as soon as it can.
  $effect(() => {
    const item = current
    if (item && ready && item.stage === null && !item.error && (item.maskModel !== model || !item.result)) void process(item)
  })

  // ---- running ----------------------------------------------------------------

  function hexToRgb(hex: string): [number, number, number] {
    const v = parseInt(hex.slice(1), 16)
    return [(v >> 16) & 255, (v >> 8) & 255, v & 255]
  }

  function background(): NobgBackground {
    if (bgKind === 'color') return { kind: 'color', color: hexToRgb(bgColor) }
    if (bgKind === 'image' && bgImage) return { kind: 'image', path: bgImage }
    if (bgKind === 'mask') return { kind: 'mask' }
    return { kind: 'transparent' }
  }

  function params(strokes: NobgStroke[]): NobgParams {
    return { edge, decontaminate, strokes, background: background(), trim }
  }

  /** Mask (when missing for the chosen model) and then a render. */
  async function process(item: Item): Promise<void> {
    if (item.stage !== null || !ready) return
    if (item.maskModel !== model || !item.mask) {
      item.stage = 'mask'
      item.cancelling = false
      item.error = null
      item.progress = 0
      const jobId = ipc.newJobId('remove-background')
      item.jobId = jobId
      const wanted = model
      try {
        item.mask = await ipc.removeBgMask(jobId, item.info.path, wanted)
        item.maskModel = wanted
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

  /** A render over the existing mask; a newer request replaces an older one. */
  async function render(item: Item): Promise<void> {
    if (!item.mask || item.stage === 'mask') return
    const gen = ++item.gen
    if (item.jobId) void ipc.cancelJob(item.jobId)
    const strokes = item.strokes.slice()
    const jobId = ipc.newJobId('remove-background')
    item.jobId = jobId
    item.stage = 'render'
    item.error = null
    item.progress = 0
    try {
      const result = await ipc.removeBgRender(jobId, item.info.path, item.mask.path, params(strokes))
      if (gen !== item.gen) return
      item.result = result
      item.rendered = strokes
      item.savedPath = null
    } catch (e) {
      if (gen !== item.gen) return
      const err = ipc.asMoryError(e)
      if (err.code !== 'cancelled') item.error = err
    } finally {
      if (gen === item.gen) {
        item.stage = null
        item.jobId = null
        item.cancelling = false
        if (item === current) redrawPaint()
      }
    }
  }

  function scheduleRender(item: Item | undefined, delay = 200): void {
    if (!item) return
    clearTimeout(renderTimer)
    renderTimer = setTimeout(() => void render(item), delay)
  }

  /** An option shared by all files changed: other results are stale. */
  function optionsChanged(): void {
    for (const item of items) {
      if (item !== current && item.stage === null) {
        item.result = null
        item.savedPath = null
      }
    }
    scheduleRender(current)
  }

  function modelChanged(): void {
    // Masks of other files are recomputed when they are opened.
    for (const item of items) if (item.stage === null) item.error = null
  }

  function cancelJobs(): void {
    batchCancelled = true
    for (const item of items) {
      if (item.stage === null || !item.jobId || item.cancelling) continue
      item.cancelling = true
      ipc.cancelJob(item.jobId).catch((error) => toast(errorText(ipc.asMoryError(error))))
    }
  }

  async function pickBackgroundImage(): Promise<void> {
    const path = await open({ filters: [{ name: t('nobg.bg.imageFilter'), extensions: ['png', 'jpg', 'jpeg', 'webp', 'bmp', 'tif', 'tiff', 'gif'] }] })
    if (typeof path !== 'string') return
    bgImage = path
    bgKind = 'image'
    optionsChanged()
  }

  // ---- brush ------------------------------------------------------------------

  function cssColor(name: string): string {
    return getComputedStyle(document.documentElement).getPropertyValue(name).trim() || '#888'
  }

  /** Same dab spacing and profile as `refine::apply_strokes`. */
  function strokeDabs(stroke: NobgStroke, from: number): [number, number][] {
    const r = Math.max(0.5, stroke.size / 2)
    const pts = stroke.points
    const out: [number, number][] = from === 0 && pts[0] ? [pts[0]] : []
    for (let i = Math.max(1, from); i < pts.length; i++) {
      const a = pts[i - 1]!
      const b = pts[i]!
      const n = Math.max(1, Math.ceil(Math.hypot(b[0] - a[0], b[1] - a[1]) / Math.max(0.5, r * 0.25)))
      for (let k = 1; k <= n; k++) out.push([a[0] + ((b[0] - a[0]) * k) / n, a[1] + ((b[1] - a[1]) * k) / n])
    }
    return out
  }

  function drawDabs(ctx: CanvasRenderingContext2D, stroke: NobgStroke, dabs: [number, number][], color: string): void {
    const r = Math.max(0.5, stroke.size / 2) * paintScale
    const inner = Math.min(0.999, Math.max(0, stroke.hardness))
    for (const [x, y] of dabs) {
      const cx = x * paintScale
      const cy = y * paintScale
      const g = ctx.createRadialGradient(cx, cy, 0, cx, cy, r)
      g.addColorStop(0, color)
      g.addColorStop(inner, color)
      g.addColorStop(1, 'transparent')
      ctx.fillStyle = g
      ctx.beginPath()
      ctx.arc(cx, cy, r, 0, Math.PI * 2)
      ctx.fill()
    }
  }

  /** Tints every stroke the current result does not include yet. */
  function redrawPaint(): void {
    const ctx = paint?.getContext('2d')
    if (!ctx || !paint) return
    ctx.clearRect(0, 0, paint.width, paint.height)
    const item = current
    if (!item) return
    const keep = cssColor('--ok')
    const remove = cssColor('--danger')
    const pending = item.strokes.filter((s) => !item.rendered.includes(s))
    if (active) pending.push(active.stroke)
    for (const s of pending) drawDabs(ctx, s, strokeDabs(s, 0), s.keep ? keep : remove)
  }

  $effect(() => {
    // Redraw when the file or the layer changes.
    void current
    void paint
    void paintScale
    redrawPaint()
  })

  function brushDown(e: PointerEvent): void {
    if (e.button !== 0 || brush === 'pan' || !compare || !current?.mask) return
    e.preventDefault()
    const p = compare.clientToImage(e.clientX, e.clientY)
    const keep = (brush === 'keep') !== e.altKey
    active = {
      pointerId: e.pointerId,
      stroke: { keep, size: brushSize / scale, hardness: hardness / 100, points: [[p.x, p.y]] },
    }
    ;(e.currentTarget as Element).setPointerCapture(e.pointerId)
    const ctx = paint?.getContext('2d')
    if (ctx) drawDabs(ctx, active.stroke, strokeDabs(active.stroke, 0), cssColor(keep ? '--ok' : '--danger'))
  }

  function brushMove(e: PointerEvent): void {
    if (!compare) return
    const p = compare.clientToImage(e.clientX, e.clientY)
    cursor = p
    if (!active || e.pointerId !== active.pointerId) return
    const stroke = active.stroke
    stroke.points.push([p.x, p.y])
    const ctx = paint?.getContext('2d')
    if (ctx) drawDabs(ctx, stroke, strokeDabs(stroke, stroke.points.length - 1), cssColor(stroke.keep ? '--ok' : '--danger'))
  }

  function brushUp(e: PointerEvent): void {
    if (!active || e.pointerId !== active.pointerId) return
    const stroke = active.stroke
    active = null
    const el = e.currentTarget as Element
    if (el.hasPointerCapture(e.pointerId)) el.releasePointerCapture(e.pointerId)
    const item = current
    if (!item) return
    item.strokes.push(stroke)
    item.redo = []
    scheduleRender(item, 120)
  }

  function undo(): void {
    const item = current
    const stroke = item?.strokes.pop()
    if (!item || !stroke) return
    item.redo.push(stroke)
    redrawPaint()
    scheduleRender(item, 120)
  }

  function redo(): void {
    const item = current
    const stroke = item?.redo.pop()
    if (!item || !stroke) return
    item.strokes.push(stroke)
    redrawPaint()
    scheduleRender(item, 120)
  }

  // ---- saving (same flow as the other tools) -------------------------------------

  function isCurrentResult(item: Item, result: NobgResult): boolean {
    return items.includes(item) && item.stage === null && item.result === result
  }

  async function saveItem(item: Item, quiet = false): Promise<string | null> {
    if (!item.result || item.stage !== null) return null
    const result = item.result
    const args = {
      staged: result.path,
      source: item.info.path,
      tool: 'remove-background' as const,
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
    if (!item.result || item.stage !== null) return
    const result = item.result
    const dest = await save({ defaultPath: item.info.name.replace(/\.[^.]+$/, '.png'), filters: [{ name: 'PNG', extensions: ['png'] }] })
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

  /** Renders whatever is missing, one file after another, and saves all. */
  async function saveAll(): Promise<void> {
    if (busy || !ready) return
    batchCancelled = false
    let last: string | null = null
    for (const item of [...items]) {
      if (batchCancelled) break
      if (!item.result || item.maskModel !== model) await process(item)
      last = (await saveItem(item, true)) ?? last
    }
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
    if (!item.result || item.stage !== null) return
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
        <circle class="inner" cx={cursor.x} cy={cursor.y} r={(brushSize / 2 / scale) * (hardness / 100)} stroke-width={1 / scale} />
      </svg>
    {/if}
  {/if}
{/snippet}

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
              {#if item.error}
                <span class="error-text">{errorText(item.error)}</span>
              {:else if item.result}
                {item.result.width} × {item.result.height} · {formatBytes(item.result.bytes)}
              {:else}
                <span class="muted">{item.info.width} × {item.info.height}</span>
              {/if}
            </span>
          </span>
          {#if item.stage}<span class="bar" style="--p: {item.progress * 100}%"></span>{/if}
        </button>
        <button class="btn ghost x" title={t('files.remove')} disabled={item.stage !== null} onclick={() => removeItem(i)}>×</button>
      </div>
    {/each}
  </aside>

  <!-- preview -->
  <main class="preview">
    {#if !current}
      <div class="empty"><EmptyIntake /></div>
    {:else}
      <CompareCanvas
        bind:this={compare}
        bind:scale
        before={current.info.path}
        after={current.result?.path ?? null}
        width={current.info.width ?? 1}
        height={current.info.height ?? 1}
        {afterRect}
        checker
        leftPans={brush === 'pan'}
        children={brushLayer}
      />
    {/if}
  </main>

  <!-- settings -->
  <aside class="panel">
    {#if runtimeReady === false || (runtimeReady && installed.length === 0)}
      <p class="small">{t('nobg.needsPacks')}</p>
      <PackCard id="onnxruntime" onChange={() => void loadPacks()} />
      <p class="small muted">{t('nobg.pickModel')}</p>
      {#each MODELS as id (id)}
        <PackCard {id} onChange={() => void loadPacks()} />
      {/each}
    {:else if ready && current}
      <label>
        <span class="label">{t('nobg.model')}</span>
        <select class="field" bind:value={model} onchange={modelChanged}>
          {#each installed as id (id)}
            <option value={id}>{t(`pack.${id}.name`)}</option>
          {/each}
        </select>
      </label>
      {#if current.mask && current.maskModel === model}
        <p class="small muted">
          {t('nobg.ranOn', { provider: t(`nobg.provider.${current.mask.provider}`), seconds: (current.mask.millis / 1000).toFixed(1) })}
        </p>
      {/if}

      <span class="label">{t('nobg.brush')}</span>
      <div class="segments">
        {#each ['pan', 'keep', 'remove'] as const as b (b)}
          <button class="btn" class:primary={brush === b} title={t(`nobg.brush.${b}Tip`)} onclick={() => (brush = b)}>
            {t(`nobg.brush.${b}`)}
          </button>
        {/each}
      </div>
      {#if brush !== 'pan'}
        <label>
          <span class="label">{t('nobg.brushSize', { size: brushSize })}</span>
          <input type="range" min="2" max="400" bind:value={brushSize} />
        </label>
        <label>
          <span class="label">{t('nobg.hardness', { value: hardness })}</span>
          <input type="range" min="0" max="100" bind:value={hardness} />
        </label>
        <p class="small muted">{t('nobg.brushHint')}</p>
      {/if}

      <label>
        <span class="label">{t('nobg.edge', { value: edge })}</span>
        <input type="range" min="0" max="100" step="5" bind:value={edge} onchange={optionsChanged} />
      </label>
      <p class="small muted">{t('nobg.edgeHint')}</p>
      <label class="check">
        <input type="checkbox" bind:checked={decontaminate} onchange={optionsChanged} />
        {t('nobg.decontaminate')}
      </label>

      <span class="label">{t('nobg.background')}</span>
      <div class="segments">
        {#each BG_KINDS as kind (kind)}
          <button
            class="btn"
            class:primary={bgKind === kind}
            onclick={() => {
              if (kind === 'image' && !bgImage) {
                void pickBackgroundImage()
                return
              }
              bgKind = kind
              optionsChanged()
            }}>{t(`nobg.bg.${kind}`)}</button
          >
        {/each}
      </div>
      {#if bgKind === 'color'}
        <input class="color" type="color" bind:value={bgColor} onchange={optionsChanged} aria-label={t('nobg.bg.color')} />
      {:else if bgKind === 'image' && bgImage}
        <button class="btn" onclick={pickBackgroundImage} title={bgImage}>{t('nobg.bg.change')}</button>
      {/if}
      <label class="check">
        <input type="checkbox" bind:checked={trim} onchange={optionsChanged} />
        {t('nobg.trim')}
      </label>

      {#if activeJob}
        <JobProgress
          fileName={activeJob.stage === 'mask' ? t('nobg.findingSubject', { name: activeJob.info.name }) : activeJob.info.name}
          fraction={activeJob.progress}
          cancelling={activeJob.cancelling}
          onCancel={cancelJobs}
        />
      {/if}

      {#if current.error}
        <p class="error-text small">{errorText(current.error)}</p>
        <button class="btn" onclick={() => {
          current.error = null
        }}>{t('nobg.retry')}</button>
      {/if}

      {#if current.result}
        <div class="result">
          <span>{t('result.size', { w: current.result.width ?? 0, h: current.result.height ?? 0, size: formatBytes(current.result.bytes) })}</span>
          <div class="actions">
            <button class="btn primary" title="Ctrl+S" disabled={current.stage !== null} onclick={() => saveItem(current)}>{t('action.save')}</button>
            <button class="btn" title="Ctrl+Shift+S" disabled={current.stage !== null} onclick={() => saveAs(current)}>{t('action.saveAs')}</button>
            <button class="btn" title="Ctrl+C" disabled={current.stage !== null} onclick={() => copy(current)}>{t('action.copy')}</button>
            <button class="btn drag-file" disabled={current.stage !== null} onpointerdown={(e) => startDrag(e, current.result!.path)} onlostpointercapture={(e) => stopDrag(e.pointerId)}>{t('action.dragFile')}</button>
            {#if current.savedPath}
              <button class="btn" onclick={() => showInFolder(current.savedPath!)}>{t('action.showInFolder')}</button>
            {/if}
            {#if items.length > 1}
              <button class="btn" title="Ctrl+Alt+S" disabled={busy} onclick={saveAll}>{t('action.saveAll')}</button>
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

  /* Brush layers, in image units inside the canvas. */
  .paint,
  .hit,
  .cursor {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }

  .paint {
    opacity: 0.45;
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

  .cursor circle.inner {
    stroke: var(--text-3);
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

  .color {
    width: 100%;
    height: 32px;
    padding: 0;
    border: 1px solid var(--border-2);
    border-radius: var(--r-sm);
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

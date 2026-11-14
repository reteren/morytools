<!--
  Font Maker (docs/tools/font-maker.md): draw every character over a stencil
  and get a real font.

    every character, with progress (left) · the glyph canvas and a live line
    of text in the font being made (center) · brush, hand assist, stencil,
    guides, spacing, export (right)

  The drawing stays here (strokes in font units); Rust paints, traces and
  writes the font (`font_build`). The live line is that font, built into
  staging after each change and loaded as a FontFace. The project is kept
  in an autosave file and can be saved as `.moryfont`.
-->
<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { open, save } from '@tauri-apps/plugin-dialog'

  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { isEditable, shortcutKey } from '../../lib/keys'
  import { evalNumber, numeric } from '../../lib/numeric'
  import { screenGuard, toast, toastSaved } from '../../lib/stores/app.svelte'
  import type { FontGlyph, FontProject, FontStroke } from '../../lib/types'
  import FontPicker from '../editor/FontPicker.svelte'
  import { ensureFont } from '../editor/core/fontload'
  import { line, mirror, snapAngle, snapToGuides, StrokeBuilder, taper, type StrokePoint } from './core/assist'
  import { ALL_CHARS, CHAR_GROUPS } from './core/charset'
  import { emptyGlyph, isDrawn, newProject, normalize } from './core/project'
  import { inkBounds, paintStroke, paintStrokes, toScreen, toUnits, token, type View } from './core/render'

  const PREFS_KEY = 'morytools.fontMaker'
  const AUTOSAVE_MS = 800
  const PREVIEW_MS = 450
  const HISTORY_MAX = 300

  interface Prefs {
    current: string
    tool: 'brush' | 'eraser'
    size: number
    assist: boolean
    strength: number
    snap: boolean
    mirror: boolean
    stencil: boolean
    stencilFont: string
    stencilOpacity: number
    previewText: string
    previewSize: number
  }

  const prefs = loadPrefs()
  let project = $state<FontProject>(newProject())
  let loaded = $state(false)
  let current = $state(prefs.current)
  let tool = $state<'brush' | 'eraser'>(prefs.tool)
  let size = $state(prefs.size)
  let assist = $state(prefs.assist)
  let strength = $state(prefs.strength)
  let snap = $state(prefs.snap)
  let mirrorOn = $state(prefs.mirror)
  let stencil = $state(prefs.stencil)
  let stencilFont = $state(prefs.stencilFont)
  let stencilOpacity = $state(prefs.stencilOpacity)
  let previewText = $state(prefs.previewText)
  let previewSize = $state(prefs.previewSize)
  let fonts = $state<string[]>([])
  let previewFamily = $state<string | null>(null)
  let busy = $state(false)
  let confirmNew = $state(false)

  // Undo: whole-glyph snapshots, newest last.
  type Change = { ch: string; before: FontGlyph | undefined; after: FontGlyph | undefined }
  let undoStack: Change[] = []
  let redoStack: Change[] = []
  let canUndo = $state(false)
  let canRedo = $state(false)

  const glyph = $derived(project.glyphs[current])
  const drawnCount = $derived(ALL_CHARS.filter((c) => isDrawn(project, project.glyphs[c])).length)
  /** The live line when nothing is typed: every drawn character. */
  const drawnText = $derived(ALL_CHARS.filter((c) => isDrawn(project, project.glyphs[c])).join(''))
  const guides = $derived([
    project.metrics.descender,
    0,
    project.metrics.xHeight,
    project.metrics.capHeight,
    project.metrics.ascender,
  ])

  function loadPrefs(): Prefs {
    const fallback: Prefs = {
      current: 'A',
      tool: 'brush',
      size: 70,
      assist: true,
      strength: 0.5,
      snap: true,
      mirror: false,
      stencil: true,
      stencilFont: 'Arial',
      stencilOpacity: 0.22,
      previewText: '',
      previewSize: 48,
    }
    try {
      const raw = localStorage.getItem(PREFS_KEY)
      return raw ? { ...fallback, ...(JSON.parse(raw) as Partial<Prefs>) } : fallback
    } catch {
      return fallback
    }
  }

  $effect(() => {
    const values: Prefs = {
      current,
      tool,
      size,
      assist,
      strength,
      snap,
      mirror: mirrorOn,
      stencil,
      stencilFont,
      stencilOpacity,
      previewText,
      previewSize,
    }
    try {
      localStorage.setItem(PREFS_KEY, JSON.stringify(values))
    } catch {
      // Not remembered this time.
    }
  })

  // ---- project changes, autosave, live font -------------------------------------

  let saveTimer: ReturnType<typeof setTimeout> | null = null
  let previewTimer: ReturnType<typeof setTimeout> | null = null
  let previewRequest = 0
  let previewFace: FontFace | null = null

  function changed(): void {
    if (saveTimer) clearTimeout(saveTimer)
    saveTimer = setTimeout(() => void ipc.fontProjectSave(null, $state.snapshot(project)).catch(() => {}), AUTOSAVE_MS)
    if (previewTimer) clearTimeout(previewTimer)
    previewTimer = setTimeout(() => void rebuildPreview(), PREVIEW_MS)
  }

  async function rebuildPreview(): Promise<void> {
    const id = ++previewRequest
    if (drawnCount === 0) {
      previewFamily = null
      return
    }
    try {
      const staged = await ipc.fontBuild($state.snapshot(project), 'ttf')
      const family = `mory-font-maker-${id}`
      const face = new FontFace(family, `url("${ipc.fileUrl(staged.path)}")`)
      await face.load()
      if (id !== previewRequest) return
      document.fonts.add(face)
      if (previewFace) document.fonts.delete(previewFace)
      previewFace = face
      previewFamily = family
    } catch (e) {
      if (id === previewRequest) toast(errorText(ipc.asMoryError(e)))
    }
  }

  function setGlyph(ch: string, next: FontGlyph | undefined): void {
    if (next) project.glyphs[ch] = next
    else delete project.glyphs[ch]
    changed()
  }

  function clone(g: FontGlyph | undefined): FontGlyph | undefined {
    return g ? (JSON.parse(JSON.stringify($state.snapshot(g))) as FontGlyph) : undefined
  }

  /** A change to one glyph that Undo can take back. */
  function edit(ch: string, make: (g: FontGlyph) => FontGlyph): void {
    const before = clone(project.glyphs[ch])
    const after = make(clone(before) ?? emptyGlyph())
    undoStack.push({ ch, before, after: clone(after) })
    if (undoStack.length > HISTORY_MAX) undoStack.shift()
    redoStack = []
    canUndo = true
    canRedo = false
    setGlyph(ch, after)
  }

  function undo(): void {
    const c = undoStack.pop()
    if (!c) return
    redoStack.push(c)
    current = c.ch
    setGlyph(c.ch, clone(c.before))
    canUndo = undoStack.length > 0
    canRedo = true
    redraw()
  }

  function redo(): void {
    const c = redoStack.pop()
    if (!c) return
    undoStack.push(c)
    current = c.ch
    setGlyph(c.ch, clone(c.after))
    canUndo = true
    canRedo = redoStack.length > 0
    redraw()
  }

  function clearGlyph(): void {
    if (!isDrawn(project, glyph)) return
    edit(current, (g) => ({ ...g, strokes: [], cells: [] }))
    redraw()
  }

  function addStroke(points: StrokePoint[], erase: boolean): void {
    if (points.length === 0) return
    const round = (p: StrokePoint): StrokePoint => [Math.round(p[0] * 10) / 10, Math.round(p[1] * 10) / 10, Math.round(p[2] * 10) / 10]
    const strokes: FontStroke[] = [{ points: points.map(round), erase }]
    if (mirrorOn) strokes.push({ points: mirror(points, 500).map(round), erase })
    edit(current, (g) => ({ ...g, strokes: [...g.strokes, ...strokes] }))
  }

  function select(ch: string): void {
    current = ch
    redraw()
  }

  function step(by: number): void {
    const i = ALL_CHARS.indexOf(current)
    select(ALL_CHARS[(i + by + ALL_CHARS.length) % ALL_CHARS.length]!)
  }

  // ---- canvas ---------------------------------------------------------------------

  let wrap: HTMLDivElement
  let groupsEl: HTMLDivElement | undefined = $state()
  let canvas: HTMLCanvasElement
  let ink: HTMLCanvasElement | null = null
  let view: View = { ox: 0, oy: 0, scale: 1 }
  let cssW = 0
  let cssH = 0
  let builder: StrokeBuilder | null = null
  let lineFrom: { x: number; y: number } | null = null
  let lineTo: { x: number; y: number } | null = null
  let frame = 0

  function layout(): void {
    const rect = wrap.getBoundingClientRect()
    cssW = Math.max(1, rect.width)
    cssH = Math.max(1, rect.height)
    const dpr = window.devicePixelRatio || 1
    canvas.width = Math.round(cssW * dpr)
    canvas.height = Math.round(cssH * dpr)
    const top = project.metrics.ascender + 160
    const bottom = project.metrics.descender - 160
    const units = { w: 1100, h: top - bottom }
    const scale = Math.min(cssW / units.w, cssH / units.h) * 0.96
    view = { scale, ox: cssW / 2 - 500 * scale, oy: cssH / 2 + ((top + bottom) / 2) * scale }
    redraw()
  }

  function redraw(): void {
    if (frame) return
    frame = requestAnimationFrame(() => {
      frame = 0
      paint()
    })
  }

  function paint(): void {
    const ctx = canvas?.getContext('2d')
    if (!ctx) return
    const dpr = window.devicePixelRatio || 1
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    ctx.clearRect(0, 0, cssW, cssH)
    const faint = token('--lcd-faint', '#666')
    const dim = token('--lcd-dim', '#999')
    const text = token('--lcd-text', '#ddd')
    const accent = token('--hazard', '#e8b030')

    // Side lines of the em box and, when mirroring, its axis.
    ctx.lineWidth = 1
    ctx.setLineDash([3, 5])
    ctx.strokeStyle = faint
    const xs = mirrorOn ? [0, 500, 1000] : [0, 1000]
    for (const x of xs) {
      const [sx] = toScreen(view, x, 0)
      ctx.beginPath()
      ctx.moveTo(Math.round(sx) + 0.5, 0)
      ctx.lineTo(Math.round(sx) + 0.5, cssH)
      ctx.stroke()
    }
    ctx.setLineDash([])

    // Guides.
    const names = ['descender', 'baseline', 'xHeight', 'capHeight', 'ascender']
    ctx.font = `11px ${getComputedStyle(canvas).fontFamily}`
    ctx.textBaseline = 'bottom'
    guides.forEach((g, i) => {
      const [, sy] = toScreen(view, 0, g)
      ctx.strokeStyle = g === 0 ? accent : faint
      ctx.beginPath()
      ctx.moveTo(0, Math.round(sy) + 0.5)
      ctx.lineTo(cssW, Math.round(sy) + 0.5)
      ctx.stroke()
      ctx.fillStyle = g === 0 ? accent : dim
      ctx.fillText(t(`fontmaker.guide.${names[i]}`), 6, Math.round(sy) - 2)
    })

    // Stencil.
    if (stencil && stencilOpacity > 0) {
      ctx.save()
      ctx.globalAlpha = stencilOpacity
      ctx.fillStyle = text
      ctx.textBaseline = 'alphabetic'
      ctx.font = `${1000 * view.scale}px "${stencilFont}", sans-serif`
      const w = ctx.measureText(current).width
      const [cx, by] = toScreen(view, 500, 0)
      ctx.fillText(current, cx - w / 2, by)
      ctx.restore()
    }

    // Ink, on its own layer so the eraser cuts only ink.
    if (!ink) ink = document.createElement('canvas')
    ink.width = canvas.width
    ink.height = canvas.height
    const ictx = ink.getContext('2d')!
    ictx.setTransform(dpr, 0, 0, dpr, 0, 0)
    paintStrokes(ictx, view, glyph?.strokes ?? [], text)
    const live = livePoints()
    if (live.length) {
      paintStroke(ictx, view, live, tool === 'eraser', text)
      if (mirrorOn) paintStroke(ictx, view, mirror(live, 500), tool === 'eraser', text)
    }
    ctx.setTransform(1, 0, 0, 1, 0, 0)
    ctx.drawImage(ink, 0, 0)
  }

  function livePoints(): StrokePoint[] {
    if (builder) return builder.current()
    if (lineFrom && lineTo) return line([lineFrom.x, lineFrom.y, size / 2], [lineTo.x, lineTo.y, size / 2], size / 2, 2)
    return []
  }

  function unitsAt(e: PointerEvent): { x: number; y: number } {
    const rect = canvas.getBoundingClientRect()
    const [x, y] = toUnits(view, e.clientX - rect.left, e.clientY - rect.top)
    return { x, y }
  }

  const pressureOf = (e: PointerEvent): number | null => (e.pointerType === 'pen' && e.pressure > 0 ? e.pressure : null)

  function snapY(y: number): number {
    return snap ? snapToGuides(y, guides, 14 / view.scale) : y
  }

  function onDown(e: PointerEvent): void {
    if (e.button !== 0) return
    canvas.setPointerCapture(e.pointerId)
    const p = unitsAt(e)
    if (e.shiftKey) {
      lineFrom = { x: p.x, y: snapY(p.y) }
      lineTo = lineFrom
    } else {
      builder = new StrokeBuilder(
        { on: assist, strength, radius: size / 2, pxPerUnit: view.scale, erase: tool === 'eraser' },
        p.x,
        p.y,
        e.timeStamp,
        pressureOf(e),
      )
    }
    redraw()
  }

  function onMove(e: PointerEvent): void {
    if (lineFrom) {
      const end = snapAngle(lineFrom, unitsAt(e))
      const y = snapY(end.y)
      if (y !== end.y && Math.abs(end.y - lineFrom.y) > 1) {
        // Onto the guide, keeping the angle.
        const k = (y - lineFrom.y) / (end.y - lineFrom.y)
        lineTo = { x: lineFrom.x + (end.x - lineFrom.x) * k, y }
      } else lineTo = end
      redraw()
      return
    }
    if (!builder) return
    const events = e.getCoalescedEvents?.() ?? [e]
    for (const ev of events.length ? events : [e]) {
      const p = unitsAt(ev)
      builder.move(p.x, p.y, ev.timeStamp, pressureOf(ev))
    }
    redraw()
  }

  function onUp(e: PointerEvent): void {
    const erase = tool === 'eraser'
    if (lineFrom && lineTo) {
      const r = size / 2
      let pts = line([lineFrom.x, lineFrom.y, r], [lineTo.x, lineTo.y, r], r)
      if (assist && !erase) pts = taper(pts)
      addStroke(pts, erase)
    } else if (builder) {
      addStroke(builder.finish(e.timeStamp), erase)
    }
    builder = null
    lineFrom = null
    lineTo = null
    redraw()
  }

  // ---- thumbnails -----------------------------------------------------------------

  function thumb(node: HTMLCanvasElement, g: FontGlyph | undefined) {
    let last: FontGlyph | undefined | null = null
    const draw = (next: FontGlyph | undefined) => {
      if (next === last) return
      last = next
      const ctx = node.getContext('2d')
      if (!ctx) return
      const dpr = window.devicePixelRatio || 1
      const w = node.clientWidth || 40
      const h = node.clientHeight || 40
      node.width = Math.round(w * dpr)
      node.height = Math.round(h * dpr)
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
      ctx.clearRect(0, 0, w, h)
      if (!next) return
      const box = inkBounds(next.strokes)
      const top = project.metrics.ascender + 50
      const bottom = project.metrics.descender - 50
      const scale = Math.min(h / (top - bottom), box ? w / Math.max(1, box[2] - box[0] + 100) : 1)
      const mid = box ? (box[0] + box[2]) / 2 : 500
      paintStrokes(ctx, { scale, ox: w / 2 - mid * scale, oy: h / 2 + ((top + bottom) / 2) * scale }, next.strokes, token('--lcd-text', '#ddd'))
    }
    draw(g)
    return { update: draw }
  }

  // ---- files ----------------------------------------------------------------------

  async function saveFont(): Promise<void> {
    if (drawnCount === 0 || busy) return
    busy = true
    try {
      const dest = await save({
        defaultPath: `${project.name.trim() || 'My Font'}.ttf`,
        filters: [{ name: 'TrueType', extensions: ['ttf'] }],
      })
      if (!dest) return
      const staged = await ipc.fontBuild($state.snapshot(project), 'ttf')
      toastSaved(await ipc.saveResultTo(staged.path, dest))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    } finally {
      busy = false
    }
  }

  async function installFont(): Promise<void> {
    if (drawnCount === 0 || busy) return
    busy = true
    try {
      const family = await ipc.fontInstall($state.snapshot(project))
      toast(t('fontmaker.installed', { name: family }))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    } finally {
      busy = false
    }
  }

  async function saveProject(): Promise<void> {
    try {
      const dest = await save({
        defaultPath: `${project.name.trim() || 'My Font'}.moryfont`,
        filters: [{ name: 'morytools font', extensions: ['moryfont'] }],
      })
      if (!dest) return
      await ipc.fontProjectSave(dest, $state.snapshot(project))
      toastSaved(dest)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function openProject(): Promise<void> {
    try {
      const path = await open({ multiple: false, filters: [{ name: 'morytools font', extensions: ['moryfont'] }] })
      if (typeof path !== 'string') return
      const p = await ipc.fontProjectLoad(path)
      if (!p) return
      replaceProject(normalize(p))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  function replaceProject(p: FontProject): void {
    project = p
    undoStack = []
    redoStack = []
    canUndo = false
    canRedo = false
    confirmNew = false
    changed()
    layout()
  }

  // ---- fields ---------------------------------------------------------------------

  function intField(raw: string, min: number, max: number): number | null {
    const v = Math.round(evalNumber(raw))
    return Number.isFinite(v) ? Math.min(max, Math.max(min, v)) : null
  }

  function setMetric(key: keyof FontProject['metrics'], raw: string, min: number, max: number): void {
    const v = intField(raw, min, max)
    if (v === null) return
    project.metrics[key] = v
    changed()
    layout()
  }

  function setSpacing(key: keyof FontProject['spacing'], raw: string): void {
    const v = intField(raw, key === 'space' ? 0 : -500, 2000)
    if (v === null) return
    project.spacing[key] = v
    changed()
  }

  function setBearing(side: 'left' | 'right', raw: string): void {
    const v = raw.trim() === '' ? null : intField(raw, -500, 2000)
    if (raw.trim() !== '' && v === null) return
    edit(current, (g) => ({ ...g, [side]: v }))
  }

  // ---- keys -----------------------------------------------------------------------

  const onScreen = screenGuard()

  function onKey(e: KeyboardEvent): void {
    if (!onScreen()) return
    const k = shortcutKey(e)
    const mod = e.ctrlKey || e.metaKey
    if (mod && !e.altKey) {
      if (k === 'z' && !e.shiftKey) {
        e.preventDefault()
        undo()
      } else if (k === 'y' || (k === 'z' && e.shiftKey)) {
        e.preventDefault()
        redo()
      } else if (k === 's' && !e.shiftKey) {
        e.preventDefault()
        void saveFont()
      }
      return
    }
    if (isEditable(e.target) || e.altKey) return
    if (k === 'b') tool = 'brush'
    else if (k === 'e') tool = 'eraser'
    else if (k === '[') size = Math.max(4, size - 6)
    else if (k === ']') size = Math.min(300, size + 6)
    else if (k === 'arrowright') step(1)
    else if (k === 'arrowleft') step(-1)
    else if (k === 'delete') clearGlyph()
    else return
    e.preventDefault()
    redraw()
  }

  // Redraw when the font of the stencil arrives, the design or theme changes, or options move.
  $effect(() => {
    const face = stencilFont
    void ensureFont(face).then(() => redraw())
  })
  $effect(() => {
    void [stencil, stencilOpacity, mirrorOn, current, glyph]
    redraw()
  })

  onMount(() => {
    const ro = new ResizeObserver(() => layout())
    ro.observe(wrap)
    const mo = new MutationObserver(() => redraw())
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ['data-design', 'style'] })
    void ipc.editorFonts().then((list) => (fonts = list))
    void ipc
      .fontProjectLoad(null)
      .then((p) => {
        if (p) project = normalize(p)
      })
      .catch(() => {})
      .finally(() => {
        loaded = true
        if (!ALL_CHARS.includes(current)) current = 'A'
        layout()
        void rebuildPreview()
      })
    return () => {
      ro.disconnect()
      mo.disconnect()
      if (saveTimer) {
        clearTimeout(saveTimer)
        void ipc.fontProjectSave(null, $state.snapshot(project)).catch(() => {})
      }
      if (previewTimer) clearTimeout(previewTimer)
      if (previewFace) document.fonts.delete(previewFace)
    }
  })

  // The selected cell stays in view when it moves by keys.
  $effect(() => {
    const ch = current
    void tick().then(() => {
      // By hand: scrollIntoView also scrolls the page around the list.
      const cell = groupsEl?.querySelector<HTMLElement>(`[data-ch="${CSS.escape(ch)}"]`)
      if (!groupsEl || !cell) return
      const top = cell.getBoundingClientRect().top - groupsEl.getBoundingClientRect().top + groupsEl.scrollTop
      if (top < groupsEl.scrollTop) groupsEl.scrollTop = top - 24
      else if (top + cell.offsetHeight > groupsEl.scrollTop + groupsEl.clientHeight)
        groupsEl.scrollTop = top + cell.offsetHeight - groupsEl.clientHeight + 4
    })
  })
</script>

<svelte:window onkeydown={onKey} />

<div class="tool font-maker">
  <!-- every character -->
  <aside class="chars well beam-r">
    <div class="chars-head">
      <span class="label">{t('fontmaker.chars')}</span>
      <span class="small muted">{t('fontmaker.progress', { done: drawnCount, total: ALL_CHARS.length })}</span>
    </div>
    <div class="groups" bind:this={groupsEl}>
      {#each CHAR_GROUPS as g (g.id)}
        <section>
          <h3 class="small muted">{t(`fontmaker.group.${g.id}`)}</h3>
          <div class="cells">
            {#each g.chars as ch (ch)}
              {@const drawn = isDrawn(project, project.glyphs[ch])}
              <button class="cell" class:active={ch === current} class:drawn data-ch={ch} title={ch} onclick={() => select(ch)}>
                {#if drawn}
                  <canvas class="thumb" use:thumb={project.glyphs[ch]}></canvas>
                {:else}
                  <span class="ghost-char">{ch}</span>
                {/if}
              </button>
            {/each}
          </div>
        </section>
      {/each}
    </div>
  </aside>

  <!-- the glyph -->
  <main class="board">
    <div class="toolbar">
      <span class="current-char" title={`U+${(current.codePointAt(0) ?? 0).toString(16).toUpperCase().padStart(4, '0')}`}>{current}</span>
      <div class="segmented" role="group" aria-label={t('fontmaker.tool')}>
        <button class="btn" aria-pressed={tool === 'brush'} title={`${t('fontmaker.brushTip')} (B)`} onclick={() => (tool = 'brush')}>{t('fontmaker.brush')}</button>
        <button class="btn" aria-pressed={tool === 'eraser'} title={`${t('fontmaker.eraserTip')} (E)`} onclick={() => (tool = 'eraser')}>{t('fontmaker.eraser')}</button>
      </div>
      <label class="size small" title={`${t('fontmaker.sizeTip')} ([ ])`}>
        {t('fontmaker.size')}
        <input type="range" min="4" max="300" step="2" bind:value={size} />
        <span class="mono">{size}</span>
      </label>
      <span class="grow"></span>
      <button class="btn" disabled={!canUndo} title={`${t('fontmaker.undo')} (Ctrl+Z)`} onclick={undo}>{t('fontmaker.undo')}</button>
      <button class="btn" disabled={!canRedo} title={`${t('fontmaker.redo')} (Ctrl+Y)`} onclick={redo}>{t('fontmaker.redo')}</button>
      <button class="btn" disabled={!isDrawn(project, glyph)} title={`${t('fontmaker.clear')} (Del)`} onclick={clearGlyph}>{t('fontmaker.clear')}</button>
    </div>

    <div class="canvas-wrap well" bind:this={wrap}>
      <canvas
        bind:this={canvas}
        class:erasing={tool === 'eraser'}
        onpointerdown={onDown}
        onpointermove={onMove}
        onpointerup={onUp}
        onpointercancel={onUp}
      ></canvas>
      {#if !loaded}<span class="loading small muted">{t('fontmaker.loading')}</span>{/if}
      <span class="hint small muted">{t('fontmaker.hint')}</span>
    </div>

    <div class="preview well">
      <div class="preview-head">
        <input class="field grow" placeholder={t('fontmaker.previewPlaceholder')} bind:value={previewText} spellcheck="false" />
        <label class="size small">
          <input type="range" min="12" max="160" step="2" bind:value={previewSize} />
          <span class="mono">{previewSize}</span>
        </label>
      </div>
      {#if previewFamily}
        <p class="preview-text" style:font-family={`"${previewFamily}", serif`} style:font-size={`${previewSize}px`}>
          {previewText || drawnText}
        </p>
      {:else}
        <p class="small muted">{t('fontmaker.previewEmpty')}</p>
      {/if}
    </div>
  </main>

  <!-- options -->
  <aside class="panel plate rusted beam-l">
    <label class="opt">
      <span class="label">{t('fontmaker.name')}</span>
      <input class="field" maxlength="63" bind:value={project.name} oninput={changed} spellcheck="false" />
    </label>

    <fieldset class="opt">
      <legend>{t('fontmaker.assist')}</legend>
      <label class="check" title={t('fontmaker.assistTip')}>
        <input type="checkbox" bind:checked={assist} />
        {t('fontmaker.assistOn')}
      </label>
      {#if assist}
        <label class="opt">
          <span class="row-head small">{t('fontmaker.strength')} <span class="mono">{Math.round(strength * 100)}</span></span>
          <input type="range" min="0" max="1" step="0.05" bind:value={strength} />
        </label>
      {/if}
      <label class="check" title={t('fontmaker.snapTip')}>
        <input type="checkbox" bind:checked={snap} />
        {t('fontmaker.snap')}
      </label>
      <label class="check" title={t('fontmaker.mirrorTip')}>
        <input type="checkbox" bind:checked={mirrorOn} />
        {t('fontmaker.mirror')}
      </label>
      <p class="small muted">{t('fontmaker.lineTip')}</p>
    </fieldset>

    <fieldset class="opt">
      <legend>{t('fontmaker.stencil')}</legend>
      <label class="check">
        <input type="checkbox" bind:checked={stencil} />
        {t('fontmaker.stencilOn')}
      </label>
      {#if stencil}
        <FontPicker value={stencilFont} {fonts} onPick={(f) => (stencilFont = f)} onPreview={(f) => f && (stencilFont = f)} />
        <label class="opt">
          <span class="row-head small">{t('fontmaker.stencilOpacity')} <span class="mono">{Math.round(stencilOpacity * 100)}</span></span>
          <input type="range" min="0.05" max="0.8" step="0.01" bind:value={stencilOpacity} />
        </label>
      {/if}
    </fieldset>

    <fieldset class="opt">
      <legend>{t('fontmaker.guides')}</legend>
      <div class="numbers">
        {#each [['ascender', 100, 1500], ['capHeight', 100, 1500], ['xHeight', 50, 1500], ['descender', -800, 0]] as const as [key, min, max] (key)}
          <label class="small">
            {t(`fontmaker.guide.${key}`)}
            <input
              class="field"
              type="text"
              inputmode="numeric"
              use:numeric
              {min}
              {max}
              value={project.metrics[key]}
              onchange={(e) => {
                setMetric(key, e.currentTarget.value, min, max)
                e.currentTarget.value = String(project.metrics[key])
              }}
            />
          </label>
        {/each}
      </div>
    </fieldset>

    <fieldset class="opt">
      <legend>{t('fontmaker.spacing')}</legend>
      <div class="numbers">
        <label class="small" title={t('fontmaker.bearingTip')}>
          {t('fontmaker.left', { ch: current })}
          <input
            class="field"
            type="text"
            inputmode="numeric"
            use:numeric
            placeholder={String(project.spacing.left)}
            value={glyph?.left ?? ''}
            onchange={(e) => setBearing('left', e.currentTarget.value)}
          />
        </label>
        <label class="small" title={t('fontmaker.bearingTip')}>
          {t('fontmaker.right', { ch: current })}
          <input
            class="field"
            type="text"
            inputmode="numeric"
            use:numeric
            placeholder={String(project.spacing.right)}
            value={glyph?.right ?? ''}
            onchange={(e) => setBearing('right', e.currentTarget.value)}
          />
        </label>
        {#each ['left', 'right', 'space'] as const as key (key)}
          <label class="small">
            {t(`fontmaker.spacing.${key}`)}
            <input
              class="field"
              type="text"
              inputmode="numeric"
              use:numeric
              value={project.spacing[key]}
              onchange={(e) => {
                setSpacing(key, e.currentTarget.value)
                e.currentTarget.value = String(project.spacing[key])
              }}
            />
          </label>
        {/each}
      </div>
    </fieldset>

    <fieldset class="opt">
      <legend>{t('fontmaker.export')}</legend>
      <button class="btn primary" disabled={drawnCount === 0 || busy} title={`${t('fontmaker.saveTtfTip')} (Ctrl+S)`} onclick={saveFont}>
        {t('fontmaker.saveTtf')}
      </button>
      <button class="btn" disabled={drawnCount === 0 || busy} title={t('fontmaker.installTip')} onclick={installFont}>
        {t('fontmaker.install')}
      </button>
    </fieldset>

    <fieldset class="opt">
      <legend>{t('fontmaker.project')}</legend>
      <div class="buttons">
        <button class="btn" onclick={openProject}>{t('fontmaker.open')}</button>
        <button class="btn" onclick={saveProject}>{t('fontmaker.saveProject')}</button>
        <button class="btn" onclick={() => (confirmNew = true)}>{t('fontmaker.new')}</button>
      </div>
      {#if confirmNew}
        <div class="confirm" role="alertdialog" aria-label={t('fontmaker.new')}>
          <span class="small">{t('fontmaker.newAsk')}</span>
          <div class="buttons">
            <button class="btn" onclick={() => (confirmNew = false)}>{t('fontmaker.cancel')}</button>
            <button class="btn primary" onclick={() => replaceProject(newProject())}>{t('fontmaker.new')}</button>
          </div>
        </div>
      {/if}
    </fieldset>
  </aside>
</div>

<style>
  .tool {
    display: grid;
    grid-template-columns: 300px 1fr 300px;
    height: 100%;
    min-height: 0;
  }

  .chars {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-height: 0;
    padding: 16px 12px 16px 16px;
  }

  .chars-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
  }

  .groups {
    flex: 1;
    min-height: 0;
    overflow: auto;
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding-right: 4px;
  }

  .groups h3 {
    margin: 0 0 4px;
    font-weight: normal;
  }

  .cells {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(40px, 1fr));
    gap: 4px;
  }

  .cell {
    position: relative;
    display: grid;
    place-items: center;
    height: 44px;
    padding: 0;
    border: 0;
    border-radius: var(--r-sm);
    background: var(--well-1);
    color: var(--lcd-faint);
    font: inherit;
    font-size: var(--fs-lg);
    cursor: pointer;
  }

  .cell:hover {
    background: var(--well-2);
    color: var(--lcd-dim);
  }

  .cell.drawn {
    color: var(--lcd-text);
  }

  .cell.active {
    box-shadow: inset 0 0 0 2px var(--hazard);
  }

  .thumb {
    width: 100%;
    height: 100%;
  }

  .board {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
    min-height: 0;
    padding: 12px;
  }

  .toolbar {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .current-char {
    min-width: 1.4em;
    font-size: var(--fs-xl, 20px);
    text-align: center;
  }

  .grow {
    flex: 1;
  }

  .size {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .size input {
    width: 72px;
  }

  .canvas-wrap {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow: hidden;
  }

  canvas {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    touch-action: none;
    cursor: crosshair;
  }

  canvas.erasing {
    cursor: cell;
  }

  .hint,
  .loading {
    position: absolute;
    right: 10px;
    bottom: 8px;
    pointer-events: none;
  }

  .loading {
    left: 10px;
    top: 8px;
  }

  .preview {
    display: flex;
    flex-direction: column;
    gap: 6px;
    flex: none;
    height: 132px;
    padding: 10px 12px;
    overflow: auto;
  }

  .preview-head {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .preview-text {
    margin: 0;
    line-height: 1.25;
    color: var(--lcd-text);
    overflow-wrap: anywhere;
  }

  .panel {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-height: 0;
    overflow: auto;
    padding: 24px 20px 20px;
  }

  .panel > :global(*) {
    flex-shrink: 0;
  }

  .opt {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .check {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .row-head {
    display: flex;
    justify-content: space-between;
  }

  .mono {
    font-family: var(--font-mono);
  }

  .small {
    font-size: var(--fs-sm);
  }

  .segmented {
    display: flex;
    gap: 4px;
  }

  .numbers {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 6px 8px;
  }

  .numbers label {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .numbers .field {
    width: 100%;
  }

  .buttons {
    display: flex;
    gap: 6px;
  }

  .buttons .btn {
    flex: 1;
  }

  .confirm {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  p {
    margin: 0;
  }
</style>

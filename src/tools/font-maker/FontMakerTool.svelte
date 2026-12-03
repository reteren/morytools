<!--
  Font Maker (docs/tools/font-maker.md): draw every character over a stencil
  and get a real font.

    every character, with progress (left) · the glyph canvas and a live line
    of text in the font being made, savable as PNG (center) · mode, brush,
    hand assist, stencil, guides, spacing, export (right)

  Two modes: Vector (brush strokes, kept as chains of discs in font units,
  core/assist.ts) and Bitmap (cells of a grid, a resolution per em). Rust paints,
  traces and writes the font (`font_build`) and draws the live line as PNG
  (`font_render_png`). Undo covers every change to the project, the fields of
  the side panel included. The project is kept in an autosave file and can
  be saved as `.moryfont`.
-->
<script lang="ts">
  import { onMount, tick, untrack } from 'svelte'
  import { open, save } from '@tauri-apps/plugin-dialog'

  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { IS_MAC, isEditable, shortcutKey } from '../../lib/keys'
  import { pinch } from '../../lib/pinch'
  import { evalNumber, numeric } from '../../lib/numeric'
  import { onFiles, screenGuard, toast, toastSaved } from '../../lib/stores/app.svelte'
  import type { FontGlyph, FontMode, FontProject, FontStroke } from '../../lib/types'
  import ColorButton from '../../lib/components/ColorButton.svelte'
  import FontPicker from '../editor/FontPicker.svelte'
  import { ensureFont } from '../editor/core/fontload'
  import {
    Brush,
    DEFAULT_PEN,
    lineChain,
    simplify,
    snapAngle,
    snapToGuides,
    type BrushOptions,
    type ChainPoint,
    type PenSettings,
  } from './core/assist'
  import { ALL_CHARS, CHAR_GROUPS } from './core/charset'
  import { brushCells, cellSize, floodArea, key, lineCells, parse, resample, type Cell } from './core/pixels'
  import { emptyGlyph, isDrawn, newProject, normalize } from './core/project'
  import { chainPath, inkBounds, paintCells, paintStrokes, toScreen, toUnits, token, type View } from './core/render'

  const PREFS_KEY = 'morytools.fontMaker'
  /** 2 (3.4.0): hand assist off and the Arial stencil, also for prefs saved before. */
  const PREFS_VERSION = 2
  const AUTOSAVE_MS = 800
  const PREVIEW_MS = 450
  const HISTORY_MAX = 300
  /** Typing in one field within this time is one undo step. */
  const COALESCE_MS = 1200
  const GRIDS = [8, 10, 12, 14, 16, 20, 24, 32, 48, 64]

  type VectorTool = 'brush' | 'eraser'
  type PixelTool = 'pencil' | 'eraser' | 'fill'

  interface Prefs {
    version: number
    current: string
    vectorTool: VectorTool
    pixelTool: PixelTool
    size: number
    pixelSize: number
    pen: PenSettings
    snap: boolean
    mirror: boolean
    stencil: boolean
    stencilFont: string
    stencilOpacity: number
    previewText: string
    previewSize: number
    pngColor: string
    pngBackground: boolean
    pngBackgroundColor: string
    /** The .moryfont the drawing was last opened from or saved to. */
    projectPath: string | null
    /** Changes since it was saved there. */
    unsaved: boolean
  }

  const prefs = loadPrefs()
  let project = $state<FontProject>(newProject())
  let loaded = $state(false)
  let current = $state(prefs.current)
  let projectPath = $state<string | null>(prefs.projectPath)
  let unsaved = $state(prefs.unsaved)
  let vectorTool = $state<VectorTool>(prefs.vectorTool)
  let pixelTool = $state<PixelTool>(prefs.pixelTool)
  let size = $state(prefs.size)
  let pixelSize = $state(prefs.pixelSize)
  let pen = $state<PenSettings>(prefs.pen)
  let snap = $state(prefs.snap)
  let mirrorOn = $state(prefs.mirror)
  let stencil = $state(prefs.stencil)
  let stencilFont = $state(prefs.stencilFont)
  let stencilOpacity = $state(prefs.stencilOpacity)
  let previewText = $state(prefs.previewText)
  let previewSize = $state(prefs.previewSize)
  let pngColor = $state<[number, number, number]>(rgb(prefs.pngColor))
  let pngBackground = $state(prefs.pngBackground)
  let pngBackgroundColor = $state<[number, number, number]>(rgb(prefs.pngBackgroundColor))
  let fonts = $state<string[]>([])
  let previewFamily = $state<string | null>(null)
  let busy = $state(false)
  let confirmNew = $state(false)

  const pixel = $derived(project.mode === 'pixel')
  const glyph = $derived(project.glyphs[current])
  const drawnChars = $derived(ALL_CHARS.filter((c) => isDrawn(project, project.glyphs[c])))
  const drawnCount = $derived(drawnChars.length)
  /** The live line when nothing is typed: every drawn character. */
  const drawnText = $derived(drawnChars.join(''))
  const lineText = $derived(previewText || drawnText)
  const guides = $derived([
    project.metrics.descender,
    0,
    project.metrics.xHeight,
    project.metrics.capHeight,
    project.metrics.ascender,
  ])

  function rgb(hex: string): [number, number, number] {
    const n = Number.parseInt(hex.slice(1), 16)
    return Number.isFinite(n) ? [(n >> 16) & 255, (n >> 8) & 255, n & 255] : [0, 0, 0]
  }

  function hexOf([r, g, b]: [number, number, number]): string {
    return `#${[r, g, b].map((v) => v.toString(16).padStart(2, '0')).join('')}`
  }

  function loadPrefs(): Prefs {
    const fallback: Prefs = {
      version: PREFS_VERSION,
      current: 'A',
      vectorTool: 'brush',
      pixelTool: 'pencil',
      size: 70,
      pixelSize: 1,
      pen: { ...DEFAULT_PEN },
      snap: true,
      mirror: false,
      stencil: true,
      stencilFont: 'Arial',
      stencilOpacity: 0.65,
      previewText: '',
      previewSize: 48,
      pngColor: '#000000',
      pngBackground: false,
      pngBackgroundColor: '#ffffff',
      projectPath: null,
      unsaved: false,
    }
    try {
      const raw = localStorage.getItem(PREFS_KEY)
      if (!raw) return fallback
      const saved = JSON.parse(raw) as Partial<Prefs>
      if ((saved.version ?? 1) < 2) {
        // The old defaults, saved with everything else: the new ones replace them.
        if (saved.pen) saved.pen.assist = false
        if (!saved.stencilFont || saved.stencilFont === 'B612 Mono') saved.stencilFont = fallback.stencilFont
      }
      return { ...fallback, ...saved, version: PREFS_VERSION, pen: { ...DEFAULT_PEN, ...saved.pen } }
    } catch {
      return fallback
    }
  }

  $effect(() => {
    const values: Prefs = {
      version: PREFS_VERSION,
      current,
      vectorTool,
      pixelTool,
      size,
      pixelSize,
      pen: $state.snapshot(pen),
      snap,
      mirror: mirrorOn,
      stencil,
      stencilFont,
      stencilOpacity,
      previewText,
      previewSize,
      pngColor: hexOf(pngColor),
      pngBackground,
      pngBackgroundColor: hexOf(pngBackgroundColor),
      projectPath,
      unsaved,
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
    unsaved = true
    if (saveTimer) clearTimeout(saveTimer)
    saveTimer = setTimeout(() => void ipc.fontProjectSave(null, $state.snapshot(project)).catch(() => {}), AUTOSAVE_MS)
    if (previewTimer) clearTimeout(previewTimer)
    previewTimer = setTimeout(() => void rebuildPreview(), PREVIEW_MS)
    redraw()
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

  // ---- undo -----------------------------------------------------------------------

  /** Everything but the glyphs: name, mode, grid, guides, spacing. */
  type Meta = Omit<FontProject, 'glyphs' | 'version'>
  interface Change {
    glyphs: [string, FontGlyph | undefined, FontGlyph | undefined][]
    meta?: [Meta, Meta]
    /** Brush, stencil, PNG and other panel settings, as JSON. */
    ui?: [string, string]
    /** Changes with the same key in quick succession merge (typing a name). */
    key?: string
    at: number
    /** The glyph to show after undoing or redoing. */
    ch?: string
  }

  let undoStack: Change[] = []
  let redoStack: Change[] = []
  let canUndo = $state(false)
  let canRedo = $state(false)

  const copy = <T,>(v: T): T => (v === undefined ? v : (JSON.parse(JSON.stringify($state.snapshot(v))) as T))
  const metaOf = (p: FontProject): Meta => {
    const { glyphs: _g, version: _v, ...meta } = $state.snapshot(p)
    return copy(meta)
  }

  function push(c: Change): void {
    const last = undoStack[undoStack.length - 1]
    if (c.key && last?.key === c.key && c.at - last.at < COALESCE_MS && (c.meta || c.ui)) {
      if (c.meta && last.meta) last.meta[1] = c.meta[1]
      if (c.ui && last.ui) last.ui[1] = c.ui[1]
      last.at = c.at
    } else {
      undoStack.push(c)
      if (undoStack.length > HISTORY_MAX) undoStack.shift()
    }
    redoStack = []
    canUndo = true
    canRedo = false
  }

  function applyChange(c: Change, side: 1 | 2): void {
    for (const g of c.glyphs) {
      const v = copy(g[side])
      if (v) project.glyphs[g[0]] = v
      else delete project.glyphs[g[0]]
    }
    if (c.meta) Object.assign(project, copy(c.meta[side - 1]))
    if (c.ui) setUi(side === 1 ? c.ui[0] : c.ui[1])
    if (c.ch) current = c.ch
    changed()
    layout()
  }

  function undo(): void {
    const c = undoStack.pop()
    if (!c) return
    redoStack.push(c)
    applyChange(c, 1)
    canUndo = undoStack.length > 0
    canRedo = true
  }

  function redo(): void {
    const c = redoStack.pop()
    if (!c) return
    undoStack.push(c)
    applyChange(c, 2)
    canUndo = true
    canRedo = redoStack.length > 0
  }

  /** A change to one glyph. */
  function edit(ch: string, make: (g: FontGlyph) => FontGlyph): void {
    const before = copy(project.glyphs[ch])
    const after = make(copy(before) ?? emptyGlyph())
    push({ glyphs: [[ch, before, copy(after)]], at: Date.now(), ch })
    project.glyphs[ch] = after
    changed()
  }

  /** A change to the project's settings (and, for a new grid, its glyphs). */
  function editMeta(mutate: (p: FontProject) => void, coalesce?: string): void {
    const before = metaOf(project)
    const glyphsBefore = copy(project.glyphs)
    mutate(project)
    const after = metaOf(project)
    if (JSON.stringify(before) === JSON.stringify(after)) return
    const glyphs: Change['glyphs'] = []
    for (const ch of new Set([...Object.keys(glyphsBefore), ...Object.keys(project.glyphs)])) {
      const a = glyphsBefore[ch]
      const b = project.glyphs[ch]
      if (JSON.stringify(a) !== JSON.stringify($state.snapshot(b))) glyphs.push([ch, a, copy(b)])
    }
    push({ glyphs, meta: [before, after], key: coalesce, at: Date.now() })
    changed()
  }

  /** Settings Ctrl+Z covers besides the project: every slider, box and pick in the panels. */
  function uiState() {
    return {
      vectorTool,
      pixelTool,
      size,
      pixelSize,
      pen: $state.snapshot(pen),
      snap,
      mirror: mirrorOn,
      stencil,
      stencilFont,
      stencilOpacity,
      previewSize,
      pngColor: $state.snapshot(pngColor),
      pngBackground,
      pngBackgroundColor: $state.snapshot(pngBackgroundColor),
    }
  }

  /** The JSON of the settings Undo last put back: its echo is not a new change. */
  let uiApplied = ''
  let uiLast = ''

  function setUi(json: string): void {
    const u = JSON.parse(json) as ReturnType<typeof uiState>
    uiApplied = json
    vectorTool = u.vectorTool
    pixelTool = u.pixelTool
    size = u.size
    pixelSize = u.pixelSize
    pen = u.pen
    snap = u.snap
    mirrorOn = u.mirror
    stencil = u.stencil
    stencilFont = u.stencilFont
    stencilOpacity = u.stencilOpacity
    previewSize = u.previewSize
    pngColor = u.pngColor
    pngBackground = u.pngBackground
    pngBackgroundColor = u.pngBackgroundColor
  }

  // Every settings change is an undo step; a slider dragged is one step.
  $effect(() => {
    const now = JSON.stringify(uiState())
    untrack(() => {
      if (!uiLast || now === uiApplied) {
        uiLast = now
        uiApplied = ''
        return
      }
      if (now === uiLast) return
      const before = JSON.parse(uiLast) as Record<string, unknown>
      const after = JSON.parse(now) as Record<string, unknown>
      // Keys one level down, so two brush sliders moved one after the other stay two steps.
      const flat = (o: Record<string, unknown>) =>
        Object.entries(o).flatMap(([k, v]) =>
          v && typeof v === 'object' && !Array.isArray(v) ? Object.entries(v).map(([j, w]) => [`${k}.${j}`, w] as const) : [[k, v] as const],
        )
      const was = new Map(flat(before).map(([k, v]) => [k, JSON.stringify(v)]))
      const keys = flat(after).filter(([k, v]) => was.get(k) !== JSON.stringify(v)).map(([k]) => k)
      push({ glyphs: [], ui: [uiLast, now], key: `ui:${keys.join(',')}`, at: Date.now() })
      uiLast = now
      redraw()
    })
  })

  function clearGlyph(): void {
    if (!isDrawn(project, glyph)) return
    edit(current, (g) => (pixel ? { ...g, cells: [] } : { ...g, strokes: [] }))
  }

  function select(ch: string): void {
    current = ch
    redraw()
  }

  function step(by: number): void {
    const i = ALL_CHARS.indexOf(current)
    select(ALL_CHARS[(i + by + ALL_CHARS.length) % ALL_CHARS.length]!)
  }

  function setMode(mode: FontMode): void {
    editMeta((p) => (p.mode = mode))
    layout()
  }

  function setGrid(grid: number): void {
    const from = project.grid
    editMeta((p) => {
      p.grid = grid
      for (const [ch, g] of Object.entries(p.glyphs)) {
        if (g.cells.length) p.glyphs[ch] = { ...g, cells: resample(g.cells, from, grid) }
      }
    })
  }

  // ---- canvas ---------------------------------------------------------------------

  let wrap: HTMLDivElement
  let groupsEl: HTMLDivElement | undefined = $state()
  let canvas: HTMLCanvasElement
  let view: View = { ox: 0, oy: 0, scale: 1 }
  /** Zoom on top of "whole glyph in view", and how far the view is moved, CSS px. */
  let zoom = 1
  let panX = 0
  let panY = 0
  /** Pointer over the canvas, for the brush circle; null when outside. */
  let hover: [number, number] | null = null
  let cssW = 0
  let cssH = 0
  let frame = 0

  /*
   * Layers the size of the canvas, so a frame is a few copies, not a repaint:
   * grid, guides and stencil; the glyph's ink; the finished part of the stroke
   * being drawn (painted bit by bit as it grows); that with its tip, this frame.
   * Each is repainted only when what it shows changes (its key).
   */
  let bgLayer: HTMLCanvasElement | null = null
  let inkLayer: HTMLCanvasElement | null = null
  let liveLayer: HTMLCanvasElement | null = null
  let frameLayer: HTMLCanvasElement | null = null
  let bgKey = ''
  let inkKey = ''
  let inkGlyph: FontGlyph | undefined | null = null
  /** Bumped when the design or the stencil's font changes what the layers show. */
  let themeVersion = 0
  let fontVersion = 0

  // Vector drawing in progress: the brush (screen px), or a Shift line (font units).
  let brush: Brush | null = null
  /** Discs of the brush already on the live layer. */
  let painted = 0
  /** The view the stroke began in: its screen points become font units through it. */
  let strokeView: View = view
  let lineFrom: { x: number; y: number } | null = null
  let lineTo: { x: number; y: number } | null = null
  let erasing = false

  // Bitmap drawing in progress: the glyph's cells as they will be.
  let work: Set<string> | null = null
  let workBase: Set<string> | null = null
  let lastCell: Cell | null = null
  let lineStart: Cell | null = null
  let paintValue = true

  function layout(): void {
    if (!wrap || !canvas) return
    const rect = wrap.getBoundingClientRect()
    cssW = Math.max(1, rect.width)
    cssH = Math.max(1, rect.height)
    const dpr = window.devicePixelRatio || 1
    canvas.width = Math.round(cssW * dpr)
    canvas.height = Math.round(cssH * dpr)
    const top = project.metrics.ascender + 160
    const bottom = project.metrics.descender - 160
    const units = { w: 1100, h: top - bottom }
    const scale = Math.min(cssW / units.w, cssH / units.h) * 0.96 * zoom
    view = { scale, ox: cssW / 2 - 500 * scale + panX, oy: cssH / 2 + ((top + bottom) / 2) * scale + panY }
    redraw()
  }

  function zoomAt(factor: number, sx: number, sy: number): void {
    const [ux, uy] = toUnits(view, sx, sy)
    zoom = Math.min(16, Math.max(0.25, zoom * factor))
    panX = 0
    panY = 0
    layout()
    // Keep the point under the pointer where it was.
    const [nx, ny] = toScreen(view, ux, uy)
    panX = sx - nx
    panY = sy - ny
  }

  function onPinch(factor: number, clientX: number, clientY: number): void {
    if (brush || lineFrom || work) return
    const r = canvas.getBoundingClientRect()
    zoomAt(factor, clientX - r.left, clientY - r.top)
    layout()
  }

  /** Ctrl+wheel zooms around the pointer; the wheel moves the view (Shift: sideways). */
  function onWheel(e: WheelEvent): void {
    e.preventDefault()
    // The stroke being drawn is in screen pixels: the view holds still under it.
    if (brush || lineFrom || work) return
    if (e.ctrlKey || e.metaKey) {
      zoomAt(Math.exp(-e.deltaY * 0.0015), e.offsetX, e.offsetY)
    } else {
      const lines = e.deltaMode === 1 ? 32 : 1
      const dx = (e.shiftKey ? e.deltaY : e.deltaX) * lines
      const dy = (e.shiftKey ? 0 : e.deltaY) * lines
      panX -= dx
      panY -= dy
    }
    layout()
  }

  function fitView(): void {
    zoom = 1
    panX = 0
    panY = 0
    layout()
  }

  function redraw(): void {
    if (frame) return
    frame = requestAnimationFrame(() => {
      frame = 0
      paint()
    })
  }

  /** The bitmap box in cells: [first column, first row, end column, end row). */
  function pixelBox(): [number, number, number, number] {
    const cell = cellSize(project.grid)
    return [-2, Math.floor(project.metrics.descender / cell) - 1, project.grid + 2, Math.ceil(project.metrics.ascender / cell) + 1]
  }

  /** `canvas`-sized: a new layer, or the old one resized (which clears it). */
  function layer(c: HTMLCanvasElement | null): HTMLCanvasElement {
    const l = c ?? document.createElement('canvas')
    if (l.width !== canvas.width || l.height !== canvas.height) {
      l.width = canvas.width
      l.height = canvas.height
    }
    return l
  }

  function context(l: HTMLCanvasElement, dpr: number, clear: boolean): CanvasRenderingContext2D {
    const c = l.getContext('2d')!
    c.setTransform(1, 0, 0, 1, 0, 0)
    c.globalCompositeOperation = 'source-over'
    c.globalAlpha = 1
    if (clear) c.clearRect(0, 0, l.width, l.height)
    c.setTransform(dpr, 0, 0, dpr, 0, 0)
    return c
  }

  function paint(): void {
    const ctx = canvas?.getContext('2d')
    if (!ctx) return
    const dpr = window.devicePixelRatio || 1
    const text = token('--lcd-text', '#ddd')
    const accent = token('--hazard', '#e8b030')
    const danger = token('--danger', '#d04a3a')

    bgLayer = layer(bgLayer)
    const bk = JSON.stringify([
      bgLayer.width,
      bgLayer.height,
      view,
      pixel,
      project.grid,
      mirrorOn,
      guides,
      stencil,
      stencilFont,
      stencilOpacity,
      current,
      themeVersion,
      fontVersion,
      t('fontmaker.guide.baseline'),
    ])
    if (bk !== bgKey) {
      bgKey = bk
      paintBackground(context(bgLayer, dpr, true), text, accent)
    }

    // Ink, on its own layer so the eraser cuts only ink.
    inkLayer = layer(inkLayer)
    const ik = JSON.stringify([inkLayer.width, inkLayer.height, view, pixel, project.grid, themeVersion])
    if (ik !== inkKey || inkGlyph !== glyph || work) {
      inkKey = ik
      inkGlyph = glyph
      const ictx = context(inkLayer, dpr, true)
      if (pixel) {
        const cells = work ? [...work].map(parse) : (glyph?.cells ?? [])
        paintCells(ictx, view, cells, cellSize(project.grid), text)
      } else paintStrokes(ictx, view, $state.snapshot(glyph?.strokes ?? []), text)
    }

    ctx.setTransform(1, 0, 0, 1, 0, 0)
    ctx.globalCompositeOperation = 'source-over'
    ctx.globalAlpha = 1
    ctx.clearRect(0, 0, canvas.width, canvas.height)
    ctx.drawImage(inkLayer, 0, 0)
    const live = !pixel && paintLive(dpr, erasing ? danger : text)
    if (live && frameLayer) {
      ctx.globalCompositeOperation = erasing ? 'destination-out' : 'source-over'
      ctx.drawImage(frameLayer, 0, 0)
    }
    ctx.globalCompositeOperation = 'destination-over'
    ctx.drawImage(bgLayer, 0, 0)
    ctx.globalCompositeOperation = 'source-over'
    // The eraser's path stays visible while it is drawn, so erasing is never silent.
    if (live && erasing && frameLayer) {
      ctx.globalAlpha = 0.35
      ctx.drawImage(frameLayer, 0, 0)
      ctx.globalAlpha = 1
    }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)

    // What the brush covers, under the pointer.
    if (hover) {
      const eraser = pixel ? pixelTool === 'eraser' : vectorTool === 'eraser'
      ctx.save()
      ctx.lineWidth = 1
      ctx.strokeStyle = eraser ? danger : accent
      ctx.setLineDash(eraser ? [3, 3] : [])
      ctx.beginPath()
      if (pixel) {
        const cell = cellSize(project.grid)
        const [ux, uy] = toUnits(view, ...hover)
        const n = pixelTool === 'fill' ? 1 : pixelSize
        const from = -Math.floor((n - 1) / 2)
        const c = Math.floor(ux / cell) + from
        const r = Math.floor(uy / cell) + from
        const [x0, y0] = toScreen(view, c * cell, (r + n) * cell)
        const [x1, y1] = toScreen(view, (c + n) * cell, r * cell)
        ctx.rect(Math.round(x0) + 0.5, Math.round(y0) + 0.5, Math.round(x1 - x0), Math.round(y1 - y0))
      } else {
        ctx.arc(hover[0], hover[1], Math.max(2, (size * view.scale) / 2), 0, Math.PI * 2)
      }
      ctx.stroke()
      ctx.restore()
    }
  }

  /** Bitmap grid, the em box's sides (and mirror axis), guides and the stencil. */
  function paintBackground(ctx: CanvasRenderingContext2D, text: string, accent: string): void {
    const faint = token('--lcd-faint', '#666')
    const dim = token('--lcd-dim', '#999')
    if (pixel) {
      const cell = cellSize(project.grid)
      if (cell * view.scale >= 5) {
        const [c0, r0, c1, r1] = pixelBox()
        ctx.save()
        ctx.globalAlpha = 0.35
        ctx.strokeStyle = faint
        ctx.lineWidth = 1
        ctx.beginPath()
        for (let c = c0; c <= c1; c++) {
          const [x] = toScreen(view, c * cell, 0)
          ctx.moveTo(Math.round(x) + 0.5, toScreen(view, 0, r1 * cell)[1])
          ctx.lineTo(Math.round(x) + 0.5, toScreen(view, 0, r0 * cell)[1])
        }
        for (let r = r0; r <= r1; r++) {
          const [, y] = toScreen(view, 0, r * cell)
          ctx.moveTo(toScreen(view, c0 * cell, 0)[0], Math.round(y) + 0.5)
          ctx.lineTo(toScreen(view, c1 * cell, 0)[0], Math.round(y) + 0.5)
        }
        ctx.stroke()
        ctx.restore()
      }
    }

    ctx.lineWidth = 1
    ctx.setLineDash([3, 5])
    ctx.strokeStyle = faint
    for (const x of mirrorOn ? [0, 500, 1000] : [0, 1000]) {
      const [sx] = toScreen(view, x, 0)
      ctx.beginPath()
      ctx.moveTo(Math.round(sx) + 0.5, 0)
      ctx.lineTo(Math.round(sx) + 0.5, cssH)
      ctx.stroke()
    }
    ctx.setLineDash([])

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
  }

  function brushOptions(realPressure: boolean): BrushOptions {
    return {
      radius: (size * view.scale) / 2,
      pen: $state.snapshot(pen),
      pxPerUnit: view.scale,
      even: !pen.assist || erasing,
      realPressure,
    }
  }

  /**
   * The stroke being drawn, with its mirror, into `frameLayer`: the brush's
   * newly finished discs go onto the live layer once, the tip is painted over
   * a copy of it. False when nothing is being drawn.
   */
  function paintLive(dpr: number, color: string): boolean {
    const axis = toScreen(view, 500, 0)[0]
    const fill = (c: CanvasRenderingContext2D, pts: ChainPoint[]) => {
      c.fillStyle = color
      c.beginPath()
      chainPath(c, pts)
      if (mirrorOn) chainPath(c, pts, 2 * axis, 0, -1, 1)
      c.fill('nonzero')
    }
    let tip: ChainPoint[]
    if (brush) {
      const resized = !liveLayer || liveLayer.width !== canvas.width || liveLayer.height !== canvas.height
      liveLayer = layer(liveLayer)
      if (resized) painted = 0
      const settled = brush.settled
      if (settled > painted) {
        fill(context(liveLayer, dpr, painted === 0), brush.chain.slice(Math.max(0, painted - 1), settled))
        painted = settled
      }
      tip = brush.tip()
    } else if (lineFrom && lineTo) {
      tip = lineChain(toScreen(view, lineFrom.x, lineFrom.y), toScreen(view, lineTo.x, lineTo.y), brushOptions(false))
    } else return false
    frameLayer = layer(frameLayer)
    const fctx = context(frameLayer, dpr, true)
    if (brush && liveLayer && painted > 0) {
      fctx.setTransform(1, 0, 0, 1, 0, 0)
      fctx.drawImage(liveLayer, 0, 0)
      fctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    }
    fill(fctx, tip)
    return true
  }

  /** A finished chain, screen px in view `v`, as font units: fewer discs, rounded. */
  function toUnitChain(chain: ChainPoint[], v: View): ChainPoint[] {
    const round = (n: number) => Math.round(n * 10) / 10
    const units = chain.map(([x, y, r]): ChainPoint => [(x - v.ox) / v.scale, (v.oy - y) / v.scale, r / v.scale])
    return simplify(units, Math.max(0.15, 0.25 / v.scale)).map(([x, y, r]) => [round(x), round(y), Math.max(0.1, round(r))])
  }

  function localXY(e: PointerEvent): [number, number] {
    const rect = canvas.getBoundingClientRect()
    return [e.clientX - rect.left, e.clientY - rect.top]
  }

  function unitsAt(e: PointerEvent): { x: number; y: number } {
    const [x, y] = toUnits(view, ...localXY(e))
    return { x, y }
  }

  function cellAt(e: PointerEvent): Cell {
    const p = unitsAt(e)
    const cell = cellSize(project.grid)
    return [Math.floor(p.x / cell), Math.floor(p.y / cell)]
  }

  const pressureOf = (e: PointerEvent): number => (e.pointerType === 'pen' && e.pressure > 0 ? e.pressure : 0.5)

  function snapY(y: number): number {
    return snap ? snapToGuides(y, guides, 14 / view.scale) : y
  }

  /** Middle button held: the view follows the pointer, like a hand. */
  let grab: { x: number; y: number } | null = null
  let grabbing = $state(false)

  function onDown(e: PointerEvent): void {
    if (e.button === 1 && !brush && !lineFrom && !work) {
      e.preventDefault()
      canvas.setPointerCapture(e.pointerId)
      grab = { x: e.clientX, y: e.clientY }
      grabbing = true
      return
    }
    if (e.button !== 0 && e.button !== 2) return
    if (grab) return
    canvas.setPointerCapture(e.pointerId)
    if (pixel) {
      pixelDown(e)
      return
    }
    erasing = vectorTool === 'eraser' || e.button === 2
    strokeView = { ...view }
    painted = 0
    if (e.shiftKey) {
      const p = unitsAt(e)
      lineFrom = { x: p.x, y: snapY(p.y) }
      lineTo = lineFrom
    } else {
      const [x, y] = localXY(e)
      brush = new Brush(brushOptions(e.pointerType === 'pen' && e.pressure > 0), x, y, pressureOf(e), e.timeStamp)
    }
    redraw()
  }

  function onMove(e: PointerEvent): void {
    if (grab) {
      panX += e.clientX - grab.x
      panY += e.clientY - grab.y
      grab = { x: e.clientX, y: e.clientY }
      layout()
      return
    }
    hover = localXY(e)
    if (!brush && !lineFrom && !work) redraw()
    if (pixel) {
      pixelMove(e)
      return
    }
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
    if (!brush) return
    const rect = canvas.getBoundingClientRect()
    const events = e.getCoalescedEvents?.() ?? []
    for (const ev of events.length ? events : [e]) brush.add(ev.clientX - rect.left, ev.clientY - rect.top, pressureOf(ev), ev.timeStamp)
    redraw()
  }

  function onUp(e: PointerEvent): void {
    if (grab) {
      if (e.type === 'pointercancel' || e.button === 1) {
        grab = null
        grabbing = false
      }
      return
    }
    if (pixel) {
      pixelUp()
      return
    }
    let chain: ChainPoint[] | null = null
    if (brush) chain = brush.finish()
    else if (lineFrom && lineTo)
      chain = lineChain(toScreen(view, lineFrom.x, lineFrom.y), toScreen(view, lineTo.x, lineTo.y), brushOptions(false))
    if (chain?.length) {
      const points = toUnitChain(chain, brush ? strokeView : view)
      const strokes: FontStroke[] = [{ points, outline: [], erase: erasing }]
      if (mirrorOn) strokes.push({ points: points.map(([x, y, r]) => [1000 - x, y, r]), outline: [], erase: erasing })
      edit(current, (g) => ({ ...g, strokes: [...g.strokes, ...strokes] }))
    }
    brush = null
    painted = 0
    lineFrom = null
    lineTo = null
    redraw()
  }

  // ---- bitmap drawing -------------------------------------------------------------

  function mirrored(cells: Cell[]): Cell[] {
    return mirrorOn ? [...cells, ...cells.map(([c, r]): Cell => [project.grid - 1 - c, r])] : cells
  }

  function stamp(cells: Cell[]): void {
    if (!work) return
    for (const [c, r] of mirrored(cells.flatMap((cell) => brushCells(cell, pixelSize)))) {
      if (paintValue) work.add(key(c, r))
      else work.delete(key(c, r))
    }
  }

  function pixelDown(e: PointerEvent): void {
    const cell = cellAt(e)
    workBase = new Set((glyph?.cells ?? []).map((c) => key(...c)))
    work = new Set(workBase)
    paintValue = !(pixelTool === 'eraser' || e.button === 2)
    if (pixelTool === 'fill') {
      for (const [c, r] of floodArea(work, cell, pixelBox())) {
        if (paintValue) work.add(key(c, r))
        else work.delete(key(c, r))
      }
      pixelUp()
      return
    }
    lineStart = e.shiftKey ? cell : null
    lastCell = cell
    stamp([cell])
    redraw()
  }

  function pixelMove(e: PointerEvent): void {
    if (!work || !lastCell) return
    const cell = cellAt(e)
    if (lineStart) {
      // A straight line from where the button went down, redrawn as it moves.
      work = new Set(workBase)
      stamp(lineCells(lineStart, cell))
    } else if (cell[0] !== lastCell[0] || cell[1] !== lastCell[1]) {
      stamp(lineCells(lastCell, cell))
    }
    lastCell = cell
    redraw()
  }

  function pixelUp(): void {
    if (work && workBase) {
      const next = work
      const base = workBase
      const changedCells = next.size !== base.size || [...next].some((k) => !base.has(k))
      if (changedCells) edit(current, (g) => ({ ...g, cells: [...next].map(parse) }))
    }
    work = null
    workBase = null
    lastCell = null
    lineStart = null
    redraw()
  }

  // ---- thumbnails -----------------------------------------------------------------

  function thumb(node: HTMLCanvasElement, arg: { g: FontGlyph | undefined; pixel: boolean; grid: number }) {
    let last: typeof arg | null = null
    const draw = (next: typeof arg) => {
      if (last && next.g === last.g && next.pixel === last.pixel && next.grid === last.grid) return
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
      const g = next.g
      if (!g) return
      const cell = cellSize(next.grid)
      const box: [number, number, number, number] | null = next.pixel
        ? g.cells.length
          ? [Math.min(...g.cells.map((c) => c[0])) * cell, 0, (Math.max(...g.cells.map((c) => c[0])) + 1) * cell, 0]
          : null
        : inkBounds(g.strokes)
      const top = project.metrics.ascender + 50
      const bottom = project.metrics.descender - 50
      const scale = Math.min(h / (top - bottom), box ? w / Math.max(1, box[2] - box[0] + 100) : 1)
      const mid = box ? (box[0] + box[2]) / 2 : 500
      const v = { scale, ox: w / 2 - mid * scale, oy: h / 2 + ((top + bottom) / 2) * scale }
      const color = token('--lcd-text', '#ddd')
      if (next.pixel) paintCells(ctx, v, g.cells, cell, color)
      else paintStrokes(ctx, v, g.strokes, color)
    }
    draw(arg)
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

  async function linePng() {
    return ipc.fontRenderPng($state.snapshot(project), lineText, {
      size: previewSize,
      color: $state.snapshot(pngColor),
      background: pngBackground ? $state.snapshot(pngBackgroundColor) : null,
      padding: 0.25,
    })
  }

  async function savePng(): Promise<void> {
    if (!lineText.trim() || busy) return
    busy = true
    try {
      const dest = await save({
        defaultPath: `${project.name.trim() || 'My Font'}.png`,
        filters: [{ name: 'PNG', extensions: ['png'] }],
      })
      if (!dest) return
      const staged = await linePng()
      toastSaved(await ipc.saveResultTo(staged.path, dest))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    } finally {
      busy = false
    }
  }

  async function copyPng(): Promise<void> {
    if (!lineText.trim() || busy) return
    busy = true
    try {
      const staged = await linePng()
      await ipc.copyImageToClipboard(staged.path)
      toast(t('result.copied'))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    } finally {
      busy = false
    }
  }

  /** Save: into the file the project came from; the first time, it asks where. */
  async function saveProject(): Promise<void> {
    if (!projectPath) return saveProjectAs()
    await writeProject(projectPath)
  }

  async function saveProjectAs(): Promise<void> {
    try {
      const dest = await save({
        defaultPath: projectPath ?? `${project.name.trim() || 'My Font'}.moryfont`,
        filters: [{ name: 'morytools font', extensions: ['moryfont'] }],
      })
      if (dest) await writeProject(dest)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function writeProject(dest: string): Promise<void> {
    try {
      await ipc.fontProjectSave(dest, $state.snapshot(project))
      projectPath = dest
      unsaved = false
      toastSaved(dest)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  /** The project file's name, for the panel. */
  const projectFile = $derived(projectPath ? projectPath.split(/[\\/]/).pop()! : null)

  /** Font files Open and a drop take in besides projects. */
  const FONT_EXTS = ['ttf', 'otf', 'ttc', 'otc', 'woff', 'woff2']

  async function openProject(): Promise<void> {
    try {
      const path = await open({
        multiple: false,
        filters: [
          { name: t('fontmaker.openFilter'), extensions: ['moryfont', ...FONT_EXTS] },
          { name: 'morytools font', extensions: ['moryfont'] },
          { name: t('fontmaker.fontFiles'), extensions: FONT_EXTS },
        ],
      })
      if (typeof path === 'string') await openPath(path)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  /** A project opens as it is; a font file becomes a new project to edit. */
  async function openPath(path: string): Promise<void> {
    const ext = path.split('.').pop()?.toLowerCase() ?? ''
    if (FONT_EXTS.includes(ext)) return importFont(path)
    if (ext !== 'moryfont') {
      toast(t('files.unsupported', { name: path.split(/[\\/]/).pop() ?? path, ext }))
      return
    }
    const p = await ipc.fontProjectLoad(path)
    if (!p) return
    replaceProject(normalize(p))
    projectPath = path
    unsaved = false
  }

  /** Its glyphs replace the drawing as one step: Ctrl+Z brings the drawing back. */
  async function importFont(path: string): Promise<void> {
    const p = normalize(await ipc.fontImport(path, ALL_CHARS))
    const before = $state.snapshot(project)
    const keys = new Set([...Object.keys(before.glyphs), ...Object.keys(p.glyphs)])
    push({
      glyphs: [...keys].map((k) => [k, copy(before.glyphs[k]), copy(p.glyphs[k])]),
      meta: [metaOf(project), metaOf(p)],
      at: Date.now(),
      ch: current,
    })
    project = p
    confirmNew = false
    projectPath = null
    changed()
    layout()
    toast(t('fontmaker.imported', { name: p.name, count: Object.keys(p.glyphs).length }))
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

  /** Typing not yet committed: Ctrl+Z belongs to the field until Enter or leaving it. */
  function typing(e: Event): void {
    ;(e.currentTarget as HTMLElement).dataset.dirty = '1'
  }

  function committed(e: Event): void {
    delete (e.currentTarget as HTMLElement).dataset.dirty
  }

  function setSpacing(key: keyof FontProject['spacing'], raw: string): void {
    const v = intField(raw, key === 'space' ? 0 : -500, 2000)
    if (v === null) return
    editMeta((p) => (p.spacing[key] = v))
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
    if (mod && !e.altKey && (k === 'z' || k === 'y')) {
      const el = e.target as HTMLElement
      // A field being typed in, or one with text of its own (the live line), undoes its typing.
      if (isEditable(el) && (el.dataset.dirty === '1' || el.dataset.nativeUndo !== undefined)) return
      e.preventDefault()
      if (k === 'y' || e.shiftKey) redo()
      else undo()
      return
    }
    if (mod && !e.altKey && !e.shiftKey && k === '0') {
      e.preventDefault()
      fitView()
      return
    }
    if (mod && !e.altKey && !e.shiftKey && k === 's') {
      e.preventDefault()
      void saveFont()
      return
    }
    if (isEditable(e.target) || mod || e.altKey) return
    if (k === 'b' || k === 'p') {
      if (pixel) pixelTool = 'pencil'
      else vectorTool = 'brush'
    } else if (k === 'e') {
      if (pixel) pixelTool = 'eraser'
      else vectorTool = 'eraser'
    } else if (k === 'g' && pixel) pixelTool = 'fill'
    else if (k === '[') {
      if (pixel) pixelSize = Math.max(1, pixelSize - 1)
      else size = Math.max(4, size - 6)
    } else if (k === ']') {
      if (pixel) pixelSize = Math.min(8, pixelSize + 1)
      else size = Math.min(300, size + 6)
    } else if (k === '0' && mod) fitView()
    else if (k === 'arrowright') step(1)
    else if (k === 'arrowleft') step(-1)
    else if (k === 'delete') clearGlyph()
    else return
    e.preventDefault()
    redraw()
  }

  // Redraw when the stencil's font arrives, or options move.
  $effect(() => {
    const face = stencilFont
    void ensureFont(face).then(() => {
      fontVersion++
      redraw()
    })
  })
  $effect(() => {
    void [stencil, stencilOpacity, mirrorOn, current, glyph, pixel, project.grid]
    redraw()
  })

  onMount(() => {
    const ro = new ResizeObserver(() => layout())
    ro.observe(wrap)
    // Not passive: the wheel zooms and moves the canvas, never the page.
    canvas.addEventListener('wheel', onWheel, { passive: false })
    const pinching = pinch(canvas, onPinch)
    const mo = new MutationObserver(() => {
      themeVersion++
      redraw()
    })
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ['data-design', 'style'] })
    void ipc.editorFonts().then((list) => (fonts = list))
    // A dropped font file or project opens here (only the first of several).
    const offFiles = onFiles((files) => {
      const first = files[0]
      if (first) void openPath(first.path).catch((e) => toast(errorText(ipc.asMoryError(e))))
    })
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
      offFiles()
      ro.disconnect()
      mo.disconnect()
      canvas.removeEventListener('wheel', onWheel)
      pinching.destroy()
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
                  <canvas class="thumb" use:thumb={{ g: project.glyphs[ch], pixel, grid: project.grid }}></canvas>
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
    <div class="toolbar plate beam-b">
      <span class="current-char stamp" title={`U+${(current.codePointAt(0) ?? 0).toString(16).toUpperCase().padStart(4, '0')}`}>{current}</span>
      <div class="segmented" role="group" aria-label={t('fontmaker.tool')}>
        {#if pixel}
          <button class="btn" aria-pressed={pixelTool === 'pencil'} title={`${t('fontmaker.pencilTip')} (B)`} onclick={() => (pixelTool = 'pencil')}>{t('fontmaker.pencil')}</button>
          <button class="btn" aria-pressed={pixelTool === 'eraser'} title={`${t('fontmaker.eraserTip')} (E)`} onclick={() => (pixelTool = 'eraser')}>{t('fontmaker.eraser')}</button>
          <button class="btn" aria-pressed={pixelTool === 'fill'} title={`${t('fontmaker.fillTip')} (G)`} onclick={() => (pixelTool = 'fill')}>{t('fontmaker.fill')}</button>
        {:else}
          <button class="btn" aria-pressed={vectorTool === 'brush'} title={`${t('fontmaker.brushTip')} (B)`} onclick={() => (vectorTool = 'brush')}>{t('fontmaker.brush')}</button>
          <button class="btn" aria-pressed={vectorTool === 'eraser'} title={`${t('fontmaker.eraserTip')} (E)`} onclick={() => (vectorTool = 'eraser')}>{t('fontmaker.eraser')}</button>
        {/if}
      </div>
      <label class="size small" title={`${t(pixel ? 'fontmaker.pixelSizeTip' : 'fontmaker.sizeTip')} ([ ])`}>
        {t('fontmaker.size')}
        {#if pixel}
          <input type="range" min="1" max="8" step="1" bind:value={pixelSize} />
          <span class="mono">{pixelSize}</span>
        {:else}
          <input type="range" min="4" max="300" step="2" bind:value={size} />
          <span class="mono">{size}</span>
        {/if}
      </label>
      <span class="grow"></span>
      <button class="btn primary" disabled={!canUndo} title={`${t('fontmaker.undo')} (Ctrl+Z)`} onclick={undo}>{t('fontmaker.undo')}</button>
      <button class="btn primary" disabled={!canRedo} title={`${t('fontmaker.redo')} (Ctrl+Shift+Z)`} onclick={redo}>{t('fontmaker.redo')}</button>
      <button class="btn primary" disabled={!isDrawn(project, glyph)} title={`${t('fontmaker.clear')} (Del)`} onclick={clearGlyph}>{t('fontmaker.clear')}</button>
    </div>

    <div class="work">
      <div class="canvas-wrap well" bind:this={wrap}>
        <canvas
          bind:this={canvas}
          class:erasing={pixel ? pixelTool === 'eraser' : vectorTool === 'eraser'}
          class:grabbing
          onpointerdown={onDown}
          onpointermove={onMove}
          onpointerup={onUp}
          onpointercancel={onUp}
          onpointerleave={() => {
            hover = null
            redraw()
          }}
          oncontextmenu={(e) => e.preventDefault()}
          onmousedown={(e) => {
            // No autoscroll circle on the middle button.
            if (e.button === 1) e.preventDefault()
          }}
          onauxclick={(e) => e.preventDefault()}
        ></canvas>
        {#if !loaded}<span class="loading small muted">{t('fontmaker.loading')}</span>{/if}
        <span class="hint small muted">{t(pixel ? 'fontmaker.hintPixel' : 'fontmaker.hint')}</span>
      </div>

      <div class="preview well">
        <div class="preview-head">
          <input
            class="field grow"
            data-native-undo
            placeholder={t('fontmaker.previewPlaceholder')}
            bind:value={previewText}
            spellcheck="false"
          />
          <label class="size small" title={t('fontmaker.previewSizeTip')}>
            <input type="range" min="12" max="200" step="2" bind:value={previewSize} />
            <span class="mono">{previewSize}</span>
          </label>
        </div>
        {#if previewFamily}
          <p class="preview-text" style:font-family={`"${previewFamily}", serif`} style:font-size={`${previewSize}px`}>{lineText}</p>
        {:else}
          <p class="small muted">{t('fontmaker.previewEmpty')}</p>
        {/if}
        <div class="png">
          <ColorButton value={hexOf(pngColor)} label={t('fontmaker.pngColor')} onChange={(hex) => (pngColor = rgb(hex))} />
          <label class="check small">
            <input type="checkbox" bind:checked={pngBackground} />
            {t('fontmaker.pngBackground')}
          </label>
          {#if pngBackground}
            <ColorButton value={hexOf(pngBackgroundColor)} label={t('fontmaker.pngBackground')} showLabel={false} onChange={(hex) => (pngBackgroundColor = rgb(hex))} />
          {/if}
          <span class="grow"></span>
          <button class="btn" disabled={drawnCount === 0 || busy} title={t('fontmaker.copyPngTip')} onclick={copyPng}>{t('fontmaker.copyPng')}</button>
          <button class="btn" disabled={drawnCount === 0 || busy} title={t('fontmaker.savePngTip')} onclick={savePng}>{t('fontmaker.savePng')}</button>
        </div>
      </div>
    </div>
  </main>

  <!-- options -->
  <aside class="panel plate rusted beam-l">
    <section class="bay">
      <div class="bay-head">
        <span class="label">{t('fontmaker.project')}</span>
        <span class="file small" class:unsaved title={projectPath ?? ''}>
          {projectFile ? `${projectFile}${unsaved ? ' *' : ''}` : t('fontmaker.notSaved')}
        </span>
      </div>
      <div class="buttons">
        <button class="btn" title={t('fontmaker.openTip')} onclick={openProject}>{t('fontmaker.open')}</button>
        <button class="btn" title={t('fontmaker.saveTip')} onclick={saveProject}>{t('fontmaker.save')}</button>
        <button class="btn" title={t('fontmaker.saveAsTip')} onclick={saveProjectAs}>{t('fontmaker.saveProject')}</button>
        <button class="btn" title={t('fontmaker.newTip')} onclick={() => (confirmNew = true)}>{t('fontmaker.new')}</button>
      </div>
      {#if confirmNew}
        <div class="confirm" role="alertdialog" aria-label={t('fontmaker.new')}>
          <span class="small">{t('fontmaker.newAsk')}</span>
          <div class="buttons">
            <button class="btn" onclick={() => (confirmNew = false)}>{t('fontmaker.cancel')}</button>
            <button
              class="btn primary"
              onclick={() => {
                replaceProject(newProject())
                projectPath = null
                unsaved = false
              }}
            >{t('fontmaker.new')}</button>
          </div>
        </div>
      {/if}
    </section>

    <section class="bay">
      <label class="opt">
        <span class="label">{t('fontmaker.name')}</span>
        <input
          class="field"
          maxlength="63"
          value={project.name}
          oninput={(e) => {
            const v = e.currentTarget.value
            editMeta((p) => (p.name = v), 'name')
          }}
          spellcheck="false"
        />
      </label>

      <div class="opt">
        <span class="label">{t('fontmaker.mode')}</span>
        <div class="segmented" role="group" aria-label={t('fontmaker.mode')}>
          <button class="btn" aria-pressed={!pixel} title={t('fontmaker.mode.vectorTip')} onclick={() => setMode('vector')}>{t('fontmaker.mode.vector')}</button>
          <button class="btn" aria-pressed={pixel} title={t('fontmaker.mode.pixelTip')} onclick={() => setMode('pixel')}>{t('fontmaker.mode.pixel')}</button>
        </div>
      </div>
    </section>

    {#if pixel}
      <section class="bay">
        <span class="label">{t('fontmaker.bitmap')}</span>
        <label class="opt" title={t('fontmaker.gridTip')}>
          <span class="small">{t('fontmaker.grid')}</span>
          <select class="field" value={project.grid} onchange={(e) => setGrid(Number(e.currentTarget.value))}>
            {#each GRIDS as g (g)}
              <option value={g}>{t('fontmaker.gridValue', { n: g })}</option>
            {/each}
          </select>
        </label>
        <label class="check" title={t('fontmaker.mirrorTip')}>
          <input type="checkbox" bind:checked={mirrorOn} />
          {t('fontmaker.mirror')}
        </label>
        <p class="small muted">{t('fontmaker.pixelTip')}</p>
      </section>
    {:else}
      <section class="bay">
        <span class="label">{t('fontmaker.assist')}</span>
        <label class="check" title={t('fontmaker.assistTip')}>
          <input type="checkbox" bind:checked={pen.assist} />
          {t('fontmaker.assistOn')}
        </label>
        {#if pen.assist}
          {#each [['streamline', 0, 0.99], ['smoothing', 0, 0.99]] as const as [k, min, max] (k)}
            <label class="opt" title={t(`fontmaker.pen.${k}Tip`)}>
              <span class="row-head small">{t(`fontmaker.pen.${k}`)} <span class="mono">{pen[k].toFixed(2)}</span></span>
              <input type="range" {min} {max} step="0.01" bind:value={pen[k]} />
            </label>
          {/each}
          {#each [['taperStart', 0, 600], ['taperEnd', 0, 600]] as const as [k, min, max] (k)}
            <label class="opt" title={t('fontmaker.pen.taperTip')}>
              <span class="row-head small">{t(`fontmaker.pen.${k}`)} <span class="mono">{pen[k]}</span></span>
              <input type="range" {min} {max} step="10" bind:value={pen[k]} />
            </label>
          {/each}
          <label class="check" title={t('fontmaker.pen.simulateTip')}>
            <input type="checkbox" bind:checked={pen.simulatePressure} />
            {t('fontmaker.pen.simulate')}
          </label>
          {#if pen.simulatePressure}
            <label class="opt" title={t('fontmaker.pen.speedTip')}>
              <span class="row-head small">{t('fontmaker.pen.speed')} <span class="mono">{Math.round(pen.speed * 100)}</span></span>
              <input type="range" min="0" max="1" step="0.01" bind:value={pen.speed} />
            </label>
          {/if}
          <button class="btn" onclick={() => (pen = { ...DEFAULT_PEN, assist: pen.assist })}>{t('fontmaker.pen.reset')}</button>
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
      </section>
    {/if}

    <section class="bay">
      <span class="label">{t('fontmaker.stencil')}</span>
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
    </section>

    <section class="bay">
      <span class="label">{t('fontmaker.spacing')}</span>
      <div class="numbers">
        {#each ['left', 'right'] as const as side (side)}
          <label class="small" title={t('fontmaker.bearingTip')}>
            {t(`fontmaker.${side}`, { ch: current })}
            <input
              class="field"
              type="text"
              inputmode="numeric"
              use:numeric
              placeholder={String(project.spacing[side])}
              value={glyph?.[side] ?? ''}
              oninput={typing}
              onchange={(e) => {
                committed(e)
                setBearing(side, e.currentTarget.value)
              }}
            />
          </label>
        {/each}
        {#each ['left', 'right', 'space'] as const as k (k)}
          <label class="small">
            {t(`fontmaker.spacing.${k}`)}
            <input
              class="field"
              type="text"
              inputmode="numeric"
              use:numeric
              value={project.spacing[k]}
              oninput={typing}
              onchange={(e) => {
                committed(e)
                setSpacing(k, e.currentTarget.value)
                e.currentTarget.value = String(project.spacing[k])
              }}
            />
          </label>
        {/each}
      </div>
    </section>

    <section class="bay">
      <span class="label">{t('fontmaker.export')}</span>
      <button class="btn primary" disabled={drawnCount === 0 || busy} title={`${t('fontmaker.saveTtfTip')} (Ctrl+S)`} onclick={saveFont}>
        {t('fontmaker.saveTtf')}
      </button>
      <button class="btn" disabled={drawnCount === 0 || busy} title={t('fontmaker.installTip')} onclick={installFont}>
        {t(IS_MAC ? 'fontmaker.installMac' : 'fontmaker.install')}
      </button>
    </section>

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
    min-width: 0;
    min-height: 0;
  }

  /* A steel strip across the top of the board, like the PDF Editor's page bar. */
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    /* A wrapped row (longer words in other languages) stays on the right. */
    justify-content: flex-end;
    gap: 6px;
    padding: 6px 12px;
    box-shadow: none;
  }

  .current-char {
    display: grid;
    place-items: center;
    min-width: 30px;
    height: 28px;
    padding: 0 6px;
    font-size: var(--fs-lg);
  }

  .work {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 8px;
    min-height: 0;
    padding: 10px 12px 12px;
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
    width: 60px;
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

  canvas.grabbing {
    cursor: grabbing;
  }

  .hint,
  .loading {
    position: absolute;
    right: 10px;
    bottom: 8px;
    pointer-events: none;
  }

  .hint {
    left: 10px;
    text-align: end;
  }

  .loading {
    left: 10px;
    top: 8px;
  }

  .preview {
    display: flex;
    flex: none;
    flex-direction: column;
    gap: 6px;
    height: 168px;
    padding: 10px 12px;
  }

  .preview-head,
  .png {
    display: flex;
    flex: none;
    align-items: center;
    gap: 8px;
  }

  .preview-text {
    flex: 1;
    min-height: 0;
    margin: 0;
    overflow: auto;
    line-height: 1.25;
    color: var(--lcd-text);
    overflow-wrap: anywhere;
  }

  .panel {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-height: 0;
    overflow: auto;
    padding: 20px 16px 16px;
  }

  /* A group of settings: its own small plate bolted onto the panel (2.10.6,
     author: the flat grey tray "is not a colour of the program"). Another
     grain of steel, a shade colder, an iron edge, a rivet in each corner and
     rust eating in from the edges, a different crust on each plate. */
  .bay {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 12px 16px 14px;
    background:
      var(--tx-rivet) left 4px top 4px / var(--rivet) var(--rivet) no-repeat,
      var(--tx-rivet) right 4px top 4px / var(--rivet) var(--rivet) no-repeat,
      var(--tx-rivet) left 4px bottom 4px / var(--rivet) var(--rivet) no-repeat,
      var(--tx-rivet) right 4px bottom 4px / var(--rivet) var(--rivet) no-repeat,
      var(--bay-t) var(--bay-at, 0px) top / 576px 24px repeat-x,
      var(--bay-b) var(--bay-ab, 0px) bottom / 576px 24px repeat-x,
      var(--bay-l) left var(--bay-at, 0px) / 24px 576px repeat-y,
      var(--bay-r) right var(--bay-ab, 0px) / 24px 576px repeat-y,
      linear-gradient(rgb(20 24 30 / 0.16), rgb(20 24 30 / 0.16)),
      var(--tx-plate-2) var(--bay-at, 0px) 0 / 256px 256px,
      var(--steel-3);
    box-shadow:
      var(--raised),
      2px 3px 0 rgb(0 0 0 / 0.28);
  }

  .bay:nth-child(3n + 1) {
    --bay-t: var(--rust-2-t);
    --bay-b: var(--rust-2-b);
    --bay-l: var(--rust-2-l);
    --bay-r: var(--rust-2-r);
  }

  .bay:nth-child(3n + 2) {
    --bay-t: var(--rust-4-t);
    --bay-b: var(--rust-4-b);
    --bay-l: var(--rust-4-l);
    --bay-r: var(--rust-4-r);
    --bay-at: -170px;
    --bay-ab: -60px;
  }

  .bay:nth-child(3n) {
    --bay-t: var(--rust-5-t);
    --bay-b: var(--rust-5-b);
    --bay-l: var(--rust-5-l);
    --bay-r: var(--rust-5-r);
    --bay-at: -300px;
    --bay-ab: -410px;
  }

  /* Its caption: stamped, with a short yellow mark in front. */
  .bay > .label,
  .bay-head > .label,
  .bay > .opt:first-child > .label {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .bay > .label::before,
  .bay-head > .label::before,
  .bay > .opt:first-child > .label::before {
    content: '';
    width: 3px;
    height: 10px;
    background: var(--hazard);
    box-shadow: 1px 1px 0 var(--steel-1);
  }

  .bay-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
  }

  .file {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-2);
  }

  .file.unsaved {
    color: var(--ink-plate);
    font-weight: 700;
  }

  .bay-head + .buttons .btn {
    flex: 1 1 auto;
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

  .segmented .btn {
    flex: 1;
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
    flex-wrap: wrap;
    gap: 6px;
  }

  /* Longer words in other languages put the buttons on two rows rather than cutting them. */
  .buttons .btn {
    flex: 1 0 auto;
    /* Clear of the rivets. */
    padding-inline: 11px;
  }

  :global(:root[data-design='simple']) .bay {
    background: var(--surface-2);
    box-shadow: inset 0 0 0 1px var(--border-1);
  }

  :global(:root[data-design='simple']) .bay > .label::before,
  :global(:root[data-design='simple']) .bay-head > .label::before,
  :global(:root[data-design='simple']) .bay > .opt:first-child > .label::before {
    box-shadow: none;
  }

  /* The chosen tool: a yellow line along the bottom of its key. */
  .toolbar .segmented .btn[aria-pressed='true'] {
    box-shadow: var(--pressed), inset 0 -3px 0 var(--hazard);
  }

  .preview {
    position: relative;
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

<!--
  Crop & Stretch for images, GIF, animated WebP, video and audio (docs/tools/crop-stretch.md).

    file queue (left) · canvas with the crop frame + timeline (center) · fields + actions (right)

  No batch crop (Q9): files go one by one, "Next file" moves down the queue.
  Resize was folded in here (D-021): Scale W / H and Stretch. Every frame / stretch / time / speed change goes through History,
  so Ctrl+Z / Ctrl+Y undo each action.

  Stretch: the canvas shows the source stretched by (stretch.x, stretch.y),
  so the frame is drawn in display units = source px × stretch. In Stretch
  mode (button or Ctrl held) the handles change the stretch instead of the
  crop; the anchor edge stays pinned on screen, the view edge-scrolls after
  the cursor and glides back to fit on release.
-->
<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { save } from '@tauri-apps/plugin-dialog'
  import { confirm } from '../../lib/stores/confirm.svelte'
  import { revealItemInDir } from '@tauri-apps/plugin-opener'

  import AnimationTimeline from '../../lib/components/AnimationTimeline.svelte'
  import ImageCanvas from '../../lib/components/ImageCanvas.svelte'
  import AddFilesButton from '../../lib/components/AddFilesButton.svelte'
  import EmptyIntake from '../../lib/components/EmptyIntake.svelte'
  import JobProgress from '../../lib/components/JobProgress.svelte'
  import SawBar from '../../lib/components/SawBar.svelte'
  import MediaTimeline from '../../lib/components/MediaTimeline.svelte'
  import { History } from '../../lib/history'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { actionFor, isEditable, shortcutKey, keyLabel, MOD_KEY, modKey } from '../../lib/keys'
  import { evalNumber, numeric } from '../../lib/numeric'
  import { formatBytes, formatDelta, formatDuration } from '../../lib/format'
  import { app, onFiles, screenGuard, takePending, toast, toastSaved } from '../../lib/stores/app.svelte'
  import type {
    AnimationInfo,
    CropRect,
    FileInfo,
    LengthFit,
    MediaInfo,
    MoryError,
    OutputSize,
    ResampleFilter,
    StagedResult,
    TimeEdit,
    TrackParams,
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
    /** Video and audio: the tracks (startMs / endMs / speed above are the video's). */
    tracks: TrackParams
  }

  const FITS: LengthFit[] = ['pad', 'shortest', 'stretch']
  const NO_TRACKS: TrackParams = { dropVideo: false, dropAudio: false, audio: null, record: false, fit: 'pad', pieces: [] }

  /** The key list under the frame tools; `media` rows only for video and audio. */
  const KEYS: { id: string; media?: boolean }[] = [
    { id: 'draw' },
    { id: 'shift' },
    { id: 'alt' },
    { id: 'ctrl' },
    { id: 'arrows' },
    { id: 'all' },
    { id: 'enter' },
    { id: 'esc' },
    { id: 'zoom' },
    { id: 'pan' },
    { id: 'undo' },
    { id: 'play', media: true },
    { id: 'inout', media: true },
    { id: 'cut', media: true },
    { id: 'delete', media: true },
    { id: 'menu', media: true },
    { id: 'timeline', media: true },
  ]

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

  /** 4:2:0 video needs even sides; mirrors av::crop_stretch::even. */
  function evenSide(side: number): number {
    return Math.max(2, side - (side % 2))
  }

  interface Item extends Edit {
    info: FileInfo
    size: Size
    animation: AnimationInfo | null
    /** Video and audio: streams; for video a still the canvas shows and timeline thumbnails. */
    media: MediaInfo | null
    poster: string | null
    strip: string[]
    result: StagedResult | null
    savedPath: string | null
    error: MoryError | null
    busy: boolean
    cancelling: boolean
    jobId: string | null
    progress: number
    /** Find loop: its results; null until it has run. */
    loops: ipc.LoopCandidate[] | null
  }

  let items = $state<Item[]>([])
  let selected = $state(0)
  let filter = $state<ResampleFilter>('lanczos')
  let stretchMode = $state(false)
  let ctrlHeld = $state(false)
  let scale = $state(1)
  let canvas = $state<ImageCanvas>()
  // Plays the current video / audio for the timeline.
  let player = $state<HTMLMediaElement>()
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
  const cancelledJobIds = new Set<string>()
  const history = new History()

  const current = $derived(items[selected])
  const busy = $derived(items.some((item) => item.busy))
  const stretchActive = $derived(stretchMode !== ctrlHeld)
  const shownRect = $derived(draft ?? current?.rect)
  const shownStretch = $derived(draftStretch ?? current?.stretch ?? ONE)
  const stretched = $derived.by(() => {
    if (!shownRect) return false
    const out = outputOf(shownRect, shownStretch)
    return out.width !== shownRect.width || out.height !== shownRect.height
  })
  const handleSize = $derived(10 / scale)

  // ---- intake -----------------------------------------------------------------

  async function add(files: FileInfo[]): Promise<void> {
    for (const info of files) {
      if (info.kind === 'video' || info.kind === 'audio') {
        await addMedia(info)
        continue
      }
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
      push(info, size, animation, null, null)
    }
    if (items.length > 0 && selected >= items.length) selected = items.length - 1
  }

  /** Video and audio go through the FFmpeg pack: streams from ffprobe, for
   *  video a still for the canvas and thumbnails for the timeline. */
  async function addMedia(info: FileInfo): Promise<void> {
    try {
      const media = await ipc.probeMedia(info.path)
      const video = info.kind === 'video' ? media.video : null
      if (info.kind === 'video' && !video) {
        toast(t('files.unsupported', { name: info.name, ext: info.ext }))
        return
      }
      if (!video && !media.audio) {
        toast(t('files.unsupported', { name: info.name, ext: info.ext }))
        return
      }
      // A tenth in: the first frame is often black.
      const poster = video ? await ipc.videoFrame(info.path, Math.floor(media.durationMs / 10)) : null
      const item = push(info, { width: video?.width ?? 1, height: video?.height ?? 1 }, null, media, poster)
      if (video) {
        ipc
          .videoStrip(info.path, media.durationMs, STRIP_COUNT)
          .then((strip) => (item.strip = strip))
          .catch(() => {})
      }
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  const STRIP_COUNT = 12

  function mediaLine(item: Item): string {
    const m = item.media
    if (!m) return ''
    const parts = [formatDuration(m.durationMs)]
    if (m.video && !isAudio(item)) parts.push(`${m.video.width}×${m.video.height}`, m.video.codec)
    if (m.audio) parts.push(m.audio.codec, `${m.audio.sampleRate / 1000} kHz`)
    return parts.join(' · ')
  }

  function isAudio(item: Item): boolean {
    return item.media !== null && item.poster === null
  }

  function push(
    info: FileInfo,
    size: Size,
    animation: AnimationInfo | null,
    media: MediaInfo | null,
    poster: string | null,
  ): Item {
    items.push({
      info,
      size,
      animation,
      media,
      poster,
      strip: [],
      tracks: NO_TRACKS,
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
      loops: null,
    })
    return items[items.length - 1]!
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
    const next: Edit = {
      rect: item.rect,
      stretch: item.stretch,
      startMs: item.startMs,
      endMs: item.endMs,
      speed: item.speed,
      tracks: item.tracks,
      ...patch,
    }
    if (
      sameRect(next.rect, item.rect) &&
      sameStretch(next.stretch, item.stretch) &&
      next.startMs === item.startMs &&
      next.endMs === item.endMs &&
      next.speed === item.speed &&
      JSON.stringify(next.tracks) === JSON.stringify(item.tracks)
    ) {
      return
    }
    const before = {
      rect: item.rect,
      stretch: item.stretch,
      startMs: item.startMs,
      endMs: item.endMs,
      speed: item.speed,
      tracks: item.tracks,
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

  function setTracks(item: Item, patch: Partial<TrackParams>): void {
    change(item, { tracks: { ...item.tracks, ...patch } })
  }

  function setVideoTime(item: Item, edit: TimeEdit): void {
    change(item, {
      startMs: edit.startMs,
      endMs: edit.endMs,
      speed: edit.speed,
      tracks: { ...item.tracks, pieces: edit.pieces ?? [] },
    })
  }

  /** Some piece of some track plays at another speed (the pitch question). */
  function speedChanged(item: Item): boolean {
    const any = (e: TimeEdit | null) => !!e && (e.pieces?.length ? e.pieces.some((p) => p.speed !== 1) : e.speed !== 1)
    return any({ startMs: item.startMs, endMs: item.endMs, speed: item.speed, pieces: item.tracks.pieces }) || any(item.tracks.audio)
  }

  /** Output length of each kept track, ms (null when the track is off or absent). */
  function lengths(item: Item): { video: number | null; audio: number | null } {
    const total = item.media?.durationMs ?? 0
    const len = (e: TimeEdit) =>
      e.pieces?.length
        ? e.pieces.reduce((sum, p) => sum + (p.endMs - p.startMs) / p.speed, 0)
        : ((e.endMs ?? total) - (e.startMs ?? 0)) / e.speed
    const main: TimeEdit = { startMs: item.startMs, endMs: item.endMs, speed: item.speed, pieces: item.tracks.pieces }
    const hasVideo = !!item.media?.video && !isAudio(item)
    return {
      video: hasVideo && !item.tracks.dropVideo ? len(main) : null,
      audio: item.media?.audio && !item.tracks.dropAudio ? len(hasVideo && item.tracks.audio ? item.tracks.audio : main) : null,
    }
  }



  function setStretch(item: Item, s: Stretch): void {
    change(item, { stretch: clampStretch(s, item.rect) })
  }

  /** Scale W / Scale H: one axis of the stretch. */
  function setScaleAxis(item: Item, axis: keyof Stretch, value: number): void {
    if (!Number.isFinite(value) || value <= 0) return
    setStretch(item, { ...item.stretch, [axis]: value })
  }

  function round3(value: number): number {
    return Math.round(value * 1000) / 1000
  }

  /** The X / Y / W / H fields show result pixels: the crop times the stretch
   *  (for video rounded down to even sides, as it will come out). */
  function fieldValue(item: Item, rect: CropRect, s: Stretch, field: keyof CropRect): number {
    const factor = field === 'x' || field === 'width' ? s.x : s.y
    if (field === 'x' || field === 'y') return Math.round(rect[field] * factor)
    const side = Math.max(1, Math.round(rect[field] * factor))
    return item.media ? evenSide(side) : side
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
    // Typed in result pixels; the crop lives in source pixels.
    const source = value / (field === 'x' || field === 'width' ? item.stretch.x : item.stretch.y)
    setRect(item, { ...item.rect, [field]: source })
  }

  /**
   * A preset sets the frame once: the largest frame of that shape centred on
   * the picture ("Original" is the whole picture). It does not lock the
   * frame; Shift keeps proportions while dragging.
   */
  function choosePreset(next: RatioPreset): void {
    if (current) setRect(current, fitRatio(fullRect(current.size), ratioOf(next, current.size), current.size))
  }

  /** The preset the frame has right now, or '' when it matches none. */
  function presetOf(item: Item): RatioPreset | '' {
    if (isFull(item.rect, item.size)) return 'original'
    const ratio = item.rect.width / item.rect.height
    return RATIO_PRESETS.find((p) => Math.abs(ratioOf(p, item.size) / ratio - 1) < 0.01) ?? ''
  }

  function selectAll(item: Item): void {
    setRect(item, fullRect(item.size))
  }

  // ---- frame gestures ------------------------------------------------------------

  /** Pointer position in source pixels (the canvas works in stretched units). */
  function imagePoint(e: PointerEvent): { x: number; y: number } {
    const p = canvas?.clientToImage(e.clientX, e.clientY) ?? { x: 0, y: 0 }
    return { x: p.x / shownStretch.x, y: p.y / shownStretch.y }
  }

  function beginGesture(e: PointerEvent, kind: 'move' | 'draw' | Handle): void {
    if (e.button !== 0 || !current || busy) return
    ctrlHeld = modKey(e)
    const stretch = stretchMode !== modKey(e)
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
    // Shift keeps the frame's own proportion.
    const ratio = e.shiftKey ? from.width / from.height : null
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
    if (shortcutKey(e) === 'a' && !e.altKey) selectAll(item)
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
      const animated = item.animation !== null || item.media !== null
      const output = outputOf(item.rect, item.stretch)
      const resampled = output.width !== item.rect.width || output.height !== item.rect.height
      const result = await ipc.cropStretch(jobId, item.info.path, {
        crop: isAudio(item) || isFull(item.rect, item.size) ? null : item.rect,
        output: resampled && !isAudio(item) ? output : null,
        filter,
        startMs: animated ? item.startMs : null,
        endMs: animated ? item.endMs : null,
        speed: animated ? item.speed : 1,
        tracks: item.media ? item.tracks : undefined,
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

  /** Find loop: a job like Apply, its result is a list to pick a timeline range from. */
  async function findLoops(item: Item): Promise<void> {
    if (busy) return
    item.busy = true
    item.cancelling = false
    item.error = null
    item.progress = 0
    const jobId = ipc.newJobId('crop-stretch')
    item.jobId = jobId
    try {
      const loops = await ipc.findVideoLoops(jobId, item.info.path)
      if (cancelledJobIds.has(jobId)) return
      item.loops = loops
      if (loops.length === 0) toast(t('crop.loop.none'))
      else useLoop(item, loops[0]!)
    } catch (e) {
      item.error = cancelledJobIds.has(jobId) ? { code: 'cancelled', message: 'cancelled' } : ipc.asMoryError(e)
    } finally {
      cancelledJobIds.delete(jobId)
      item.busy = false
      item.cancelling = false
      item.jobId = null
    }
  }

  function useLoop(item: Item, loop: ipc.LoopCandidate): void {
    setVideoTime(item, { startMs: loop.startMs, endMs: loop.endMs, speed: item.speed, pieces: [] })
  }

  const loopTime = (ms: number) => `${Math.floor(ms / 60000)}:${((ms % 60000) / 1000).toFixed(2).padStart(5, '0')}`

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
    if (!item.result || item.busy) return
    const result = item.result
    const ext = item.info.ext
    const dest = await save({ defaultPath: item.info.name, filters: [{ name: ext.toUpperCase(), extensions: [ext] }] })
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

  async function saveAll(): Promise<void> {
    if (busy) return
    let last: string | null = null
    for (const item of items) last = (await saveItem(item, true)) ?? last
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

  /** Hidden tools stay mounted (D-053): keys belong to the one on screen. */
  const onScreen = screenGuard()

  function onKey(e: KeyboardEvent): void {
    if (!onScreen()) return
    if (e.key === MOD_KEY) ctrlHeld = true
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
    if (e.key === MOD_KEY) ctrlHeld = false
  }}
  onblur={() => (ctrlHeld = false)}
  onpointermove={(e) => {
    // Ctrl released outside the window never sends keyup; pointers carry the truth.
    ctrlHeld = modKey(e)
    moveDrag(e)
  }} onpointerup={(e) => stopDrag(e.pointerId)} onpointercancel={(e) => stopDrag(e.pointerId)} />

<div class="tool">
  <!-- queue -->
  <aside class="files well beam-r">
    {#each items as item, i (item.info.path + i)}
      <div class="file" class:active={i === selected}>
        <button class="pick" disabled={busy} onclick={() => (selected = i)}>
          {#if isAudio(item)}
            <span class="note-thumb"></span>
          {:else}
            <img src={ipc.fileUrl(item.poster ?? item.result?.path ?? item.info.path)} alt="" />
          {/if}
          <span class="fname">{item.info.name}</span>
          {#if item.busy}<SawBar fraction={item.progress} />{/if}
        </button>
        <button class="btn ghost x" title={t('files.remove')} disabled={busy} onclick={() => removeItem(i)}>×</button>
      </div>
    {/each}
    {#if items.length > 0}<AddFilesButton />{/if}
  </aside>

  <!-- canvas + timeline -->
  <main class="stage well">
    {#if !current || !shownRect}
      <div class="empty"><EmptyIntake /></div>
    {:else if isAudio(current)}
      <div class="audio-stage">
        <audio bind:this={player} src={ipc.fileUrl(current.info.path)} preload="auto"></audio>
        <p>{current.info.name}</p>
        <p class="muted small">{mediaLine(current)}</p>
      </div>
    {:else}
      <div class="canvas">
        {#key current.info.path}
          <ImageCanvas
            bind:this={canvas}
            bind:scale
            padding={24}
            path={current.poster ?? current.info.path}
            fitKey={current.info.path}
            pixelated={filter === 'nearest'}
            width={current.size.width * shownStretch.x}
            height={current.size.height * shownStretch.y}
            onCanvasKeydown={onCanvasKey}
          >
            {#if current.media}
              {@const at = current.media.durationMs / 10000}
              <!-- Over the still: shows the playing frame; a codec WebView2 cannot play leaves the still. -->
              <!-- svelte-ignore a11y_media_has_caption -->
              <video
                class="preview"
                class:pixelated={filter === 'nearest'}
                bind:this={player}
                src={ipc.fileUrl(current.info.path)}
                preload="auto"
                onloadedmetadata={(e) => (e.currentTarget.currentTime = at)}
              ></video>
            {/if}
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
    {#if current?.media}
      {@const hasVideo = !isAudio(current)}
      <MediaTimeline
        durationMs={current.media.durationMs}
        element={player}
        {hasVideo}
        hasAudio={!!current.media.audio}
        video={{ startMs: current.startMs, endMs: current.endMs, speed: current.speed, pieces: current.tracks.pieces }}
        audio={current.tracks.audio}
        videoOn={!current.tracks.dropVideo}
        audioOn={!current.tracks.dropAudio}
        record={current.tracks.record}
        strip={current.strip}
        onVideo={(edit) => setVideoTime(current, edit)}
        onAudio={(edit) => setTracks(current, { audio: edit })}
        onToggle={(track, on) => {
          // Audio files have one track; it cannot be switched off.
          if (!hasVideo) return
          const patch = track === 'video' ? { dropVideo: !on } : { dropAudio: !on }
          const next = { ...current.tracks, ...patch }
          if (next.dropVideo && next.dropAudio) toast(t('crop.bothOff'))
          else setTracks(current, patch)
        }}
      />
    {/if}
  </main>

  <!-- parameters -->
  <aside class="panel plate rusted beam-l">
    {#if current}
      {#if isAudio(current)}
        <p class="muted small">{mediaLine(current)}</p>
      {:else}
      <p class="muted small">{t('crop.original', { w: current.size.width, h: current.size.height })}</p>

      <div class="row">
        {#each ['x', 'y'] as const as axis (axis)}
          <label title={t('crop.scaleHint')}>
            <span class="label">{t(`crop.scale.${axis}`)}</span>
            <input
              class="field"
              type="text" inputmode="decimal" use:numeric
              min="0.01"
              step="0.1"
              disabled={busy}
              value={round3(shownStretch[axis])}
              onchange={(e) => {
                setScaleAxis(current, axis, evalNumber(e.currentTarget.value))
                e.currentTarget.value = String(round3(current.stretch[axis]))
              }}
            />
          </label>
        {/each}
        {#each ['width', 'height', 'x', 'y'] as const as field (field)}
          <label>
            <span class="label">{t(`crop.${field}`)}</span>
            <input
              class="field"
              type="text" inputmode="decimal" use:numeric
              min={field === 'width' || field === 'height' ? 1 : 0}
              disabled={busy}
              value={fieldValue(current, shownRect!, shownStretch, field)}
              onchange={(e) => {
                setField(current, field, evalNumber(e.currentTarget.value))
                e.currentTarget.value = String(fieldValue(current, current.rect, current.stretch, field))
              }}
            />
          </label>
        {/each}
      </div>
      {#if current.media}
        <p class="muted small">{t('crop.evenHint')}</p>
      {/if}

      <button
        class="btn"
        class:primary={stretchActive}
        aria-pressed={stretchMode}
        title={t('crop.stretchTip')}
        disabled={busy}
        onclick={() => (stretchMode = !stretchMode)}
      >
        {t('crop.stretch')}
      </button>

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
        <select class="field" value={presetOf(current)} disabled={busy} onchange={(e) => choosePreset(e.currentTarget.value as RatioPreset)}>
          <option value="" disabled hidden>{t('crop.ratio.custom')}</option>
          {#each RATIO_PRESETS as p (p)}
            <option value={p}>{t(`crop.ratio.${p}`)}</option>
          {/each}
        </select>
      </label>

      <button class="btn" title={t('crop.selectAllTip')} disabled={busy} onclick={() => selectAll(current)}>{t('crop.selectAll')}</button>
      {#if current.media?.video}
        <button class="btn" title={t('crop.loop.findTip')} disabled={busy} onclick={() => findLoops(current)}>{t('crop.loop.find')}</button>
        {#if current.loops?.length}
          <div class="loops well" role="group" aria-label={t('crop.loop.results')}>
            {#each current.loops as loop (`${loop.startMs}-${loop.endMs}`)}
              <button
                class="loop"
                class:on={current.startMs === loop.startMs && current.endMs === loop.endMs}
                aria-pressed={current.startMs === loop.startMs && current.endMs === loop.endMs}
                title={t('crop.loop.useTip')}
                disabled={busy}
                onclick={() => useLoop(current, loop)}
              >
                <span>{loopTime(loop.startMs)} – {loopTime(loop.endMs)}</span>
                <span class="len">{((loop.endMs - loop.startMs) / 1000).toFixed(1)} s</span>
                <span class="len">{loop.quality}%</span>
              </button>
            {/each}
          </div>
        {/if}
      {/if}
      <dl class="keys small">
        {#each KEYS.filter((k) => !k.media || current.media) as k (k.id)}
          <dt><kbd>{t(`crop.keys.${k.id}.key`)}</kbd></dt>
          <dd>{t(`crop.keys.${k.id}`)}</dd>
        {/each}
      </dl>
      {/if}

      {#if current.media}
        {@const len = lengths(current)}
        {@const pitchShown = speedChanged(current)}
        {@const fitShown = len.video !== null && len.audio !== null && Math.abs(len.video - len.audio) > 1}
        {#if pitchShown || fitShown}
        <fieldset>
          <legend>{t('crop.av.title')}</legend>
          {#if pitchShown}
            <label class="check" title={t('crop.av.keepPitchTip')}>
              <input
                type="checkbox"
                checked={!current.tracks.record}
                disabled={busy}
                onchange={(e) => setTracks(current, { record: !e.currentTarget.checked })}
              />
              {t('crop.av.keepPitch')}
            </label>
          {/if}
          {#if fitShown}
            <label>
              <span class="label">{t('crop.av.fit')}</span>
              <select
                class="field"
                value={current.tracks.fit}
                disabled={busy}
                onchange={(e) => setTracks(current, { fit: e.currentTarget.value as LengthFit })}
              >
                {#each FITS as f (f)}
                  <option value={f}>{t(`crop.av.fit.${f}`)}</option>
                {/each}
              </select>
            </label>
          {/if}
        </fieldset>
        {/if}
      {/if}

      <button class="btn primary" title={t('crop.applyTip')} disabled={busy} onclick={() => run(current)}>{t('action.run')}</button>

      {#if current.busy}
        <JobProgress fileName={current.info.name} fraction={current.progress} cancelling={current.cancelling} onCancel={cancelJob} />
      {/if}

      {#if current.error}
        <p class="error-text small">{errorText(current.error)}</p>
      {/if}

      {#if current.result}
        <div class="result">
          {#if current.media && (isAudio(current) || current.tracks.dropVideo)}
            <audio class="thumb" src={ipc.fileUrl(current.result.path)} controls></audio>
          {:else if current.media}
            <!-- svelte-ignore a11y_media_has_caption -->
            <video class="thumb" src={ipc.fileUrl(current.result.path)} controls></video>
          {:else}
            <img class="thumb" src={ipc.fileUrl(current.result.path)} alt="" />
          {/if}
          <span>
            {current.result.width
              ? t('result.size', { w: current.result.width, h: current.result.height ?? 0, size: formatBytes(current.result.bytes) })
              : formatBytes(current.result.bytes)}
            <span class="muted">{formatDelta(current.info.bytes, current.result.bytes)}</span>
          </span>
          <div class="actions">
            <button class="btn primary" disabled={current.busy} onclick={() => saveItem(current)} title={keyLabel('Ctrl+S')}>{t('action.save')}</button>
            <button class="btn" disabled={current.busy} onclick={() => saveAs(current)}>{t('action.saveAs')}</button>
            <button class="btn" disabled={current.busy} onclick={() => copy(current)} title={keyLabel('Ctrl+C')}>{t('action.copy')}</button>
            <button class="btn drag-file" disabled={current.busy} onpointerdown={(e) => startDrag(e, current.result!.path)} onlostpointercapture={(e) => stopDrag(e.pointerId)}>{t('action.dragFile')}</button>
            {#if current.savedPath}
              <button class="btn" onclick={() => showInFolder(current.savedPath!)}>{t('action.showInFolder')}</button>
            {/if}
            {#if items.length > 1}
              <button class="btn" disabled={busy} onclick={saveAll} title={keyLabel('Ctrl+Alt+S')}>{t('action.saveAll')}</button>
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
    padding: 6px;
  }

  .file {
    position: relative;
    display: flex;
    align-items: center;
    margin-bottom: 6px;
    border-radius: var(--r-md);
    border: 1px solid transparent;
  }

  /* The playing track of a 2000s playlist: brighter row, lit marker. */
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
    /* One screen pixel at any zoom, like the frame's line. */
    box-shadow: 0 0 0 var(--line) var(--hazard-ink);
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

  .row {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
  }

  .row .field {
    width: 100%;
  }

  .loops {
    display: flex;
    flex-direction: column;
    gap: 1px;
    padding: 3px;
    background: var(--well-0);
    box-shadow: var(--sunken);
  }

  .loop {
    display: grid;
    grid-template-columns: 1fr auto 36px;
    gap: 8px;
    align-items: center;
    height: 26px;
    padding: 0 6px;
    border: 0;
    color: var(--text-2);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
    text-align: left;
    white-space: nowrap;
    background: none;
    cursor: pointer;
  }

  .loop:hover:not(:disabled) {
    background: var(--steel-2);
  }

  .loop.on {
    color: var(--text-1);
    background: var(--steel-3);
    box-shadow: inset 2px 0 0 var(--hazard);
  }

  .loop .len {
    text-align: right;
  }

  /* Keys: the key stamped on the left, what it does on the right. */
  .keys {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 3px 8px;
    margin: 0;
    color: var(--text-2);
  }

  .keys dt,
  .keys dd {
    margin: 0;
  }

  .keys kbd {
    display: inline-block;
    padding: 0 4px;
    font: inherit;
    font-weight: 700;
    white-space: nowrap;
    color: var(--ink-plate);
    box-shadow: var(--raised-soft);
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
    /* an engraved groove across the plate */
    box-shadow: inset 0 1px 0 var(--steel-1), inset 0 2px 0 var(--steel-4);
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

  .preview {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: fill;
    pointer-events: none;
  }

  .preview.pixelated {
    image-rendering: pixelated;
  }

  .audio-stage {
    display: grid;
    place-content: center;
    gap: 6px;
    text-align: center;
  }

  .audio-stage p {
    margin: 0;
  }

  .note-thumb {
    width: 40px;
    height: 40px;
    border-radius: var(--r-sm);
    background: var(--surface-2);
  }

  fieldset {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .check {
    flex-direction: row !important;
    align-items: center;
  }
</style>

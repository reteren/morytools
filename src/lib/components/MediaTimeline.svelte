<script lang="ts">
  // Timeline for video and audio in Crop & Stretch (docs/tools/crop-stretch.md,
  // "Таймлайн"): a row per track, a switch to drop it, and the audio either
  // following the video or cut on its own. Plays through the page's
  // <video> / <audio> element.
  //
  // A track is a list of pieces of the source, played in order (one piece =
  // the whole kept part). S cuts the piece under the playhead in two; each
  // piece has its own start / end handles and speed, and a menu on right
  // click: delete, play backwards, normal speed, volume (sound). Del deletes
  // the selected piece.
  //
  // Time stretch mode (button or held Ctrl): the handles change the speed of
  // their piece instead of the cut, and the pieces show the length that
  // comes out, one after another.
  //
  // Zoom, as in an NLE: the wheel over the timeline zooms all tracks around
  // the cursor, Shift+wheel or the middle button scrolls; the ruler on top
  // re-ticks for the zoom and scrubs on click/drag. The view is kept as a
  // share of the bar (`viewStart`, `zoom`), so stretch mode growing the bar
  // does not throw it off.
  import { onMount } from 'svelte'

  import Dropdown from './Dropdown.svelte'
  import { t } from '../i18n/index.svelte'
  import { fileUrl } from '../ipc'
  import { isEditable, shortcutKey } from '../keys'
  import { evalNumber, numeric } from '../numeric'
  import type { Piece, TimeEdit } from '../types'

  type Track = 'video' | 'audio'

  let {
    durationMs,
    element,
    hasVideo,
    hasAudio,
    video,
    audio,
    videoOn,
    audioOn,
    record,
    strip,
    onVideo,
    onAudio,
    onToggle,
  }: {
    durationMs: number
    /** The element that plays the source (preview). */
    element: HTMLMediaElement | undefined
    hasVideo: boolean
    hasAudio: boolean
    /** The video track; for audio files the only one. */
    video: TimeEdit
    /** The audio's own edit; null follows the video. */
    audio: TimeEdit | null
    videoOn: boolean
    audioOn: boolean
    record: boolean
    /** Thumbnails along the video row ('' where a frame is missing). */
    strip: string[]
    onVideo: (edit: TimeEdit) => void
    onAudio: (edit: TimeEdit | null) => void
    onToggle: (track: Track, on: boolean) => void
  } = $props()

  const SPEEDS = ['0.25', '0.5', '1', '2', '4'] as const
  const MIN_SPEED = 0.25
  const MAX_SPEED = 4
  /** A cut closer than this to a piece's edge would leave a sliver. */
  const MIN_PIECE = 50
  let root: HTMLDivElement
  const bars: Partial<Record<Track, HTMLDivElement>> = {}
  let currentMs = $state(0)
  let playing = $state(false)
  let active = $state<Track>('video')
  let custom = $state<Record<Track, boolean>>({ video: false, audio: false })
  let stretchMode = $state(false)
  let ctrlHeld = $state(false)
  /** The selected piece: on the track that owns the pieces (see `owner`). */
  let selected = $state<{ track: Track; index: number } | null>(null)
  let menu = $state<{ track: Track; row: Track; index: number; x: number; y: number } | null>(null)
  /** The menu's volume while its slider is held, 0–100. */
  let menuVolume = $state<number | null>(null)
  /** The piece the preview is playing, by index in the playing track. */
  let playIndex = 0
  // Raw: replaced whole, never mutated in place.
  let drag = $state.raw<{
    track: Track
    index: number
    edge: 'start' | 'end'
    stretch: boolean
    /** Stretch: the piece's output end at the start of the drag (pinned by the start handle). */
    outEnd: number
    /** Bar scale at the start of the drag, ms per bar width. */
    scale: number
    /** Source bounds the piece may not cross (its neighbours). */
    min: number
    max: number
    pointerId: number
    button: HTMLButtonElement
  } | null>(null)
  /** The dragged piece as it is right now; `left` is its bar position in stretch mode. */
  let draft = $state<{ track: Track; index: number; piece: Piece; left: number | null } | null>(null)
  /** Visible part of the bar: from `viewStart` (share of the bar), `1 / zoom` of it wide. */
  let zoom = $state(1)
  let viewStart = $state(0)
  let ruler: HTMLDivElement | undefined = $state()
  let rulerWidth = $state(600)
  let scrub: number | null = null
  let pan: { pointerId: number; x: number; start: number } | null = null

  const duration = $derived(Math.max(1, durationMs))
  // Audio files have one row, labelled audio but edited as the main track.
  const rows = $derived<Track[]>(hasVideo ? (hasAudio ? ['video', 'audio'] : ['video']) : ['audio'])
  const linked = $derived(!hasVideo || audio === null)
  const stretchActive = $derived(drag ? drag.stretch : stretchMode !== ctrlHeld)

  function editOf(track: Track): TimeEdit {
    return track === 'audio' && hasVideo && audio ? audio : video
  }

  function follows(track: Track): boolean {
    return linked && track === 'audio' && hasVideo
  }

  /** The track whose pieces a row shows: the linked audio shows the video's. */
  function owner(track: Track): Track {
    return follows(track) ? 'video' : track
  }

  /** A track's pieces in play order; an uncut track is one piece. */
  function piecesOf(track: Track): Piece[] {
    const e = editOf(owner(track))
    if (e.pieces?.length) return e.pieces
    return [{ startMs: e.startMs ?? 0, endMs: e.endMs ?? duration, speed: e.speed, reverse: false, volume: 1 }]
  }

  /** The pieces with the dragged one as it is mid-drag. */
  function livePieces(track: Track): Piece[] {
    const list = piecesOf(track)
    if (!draft || draft.track !== owner(track)) return list
    return list.map((p, i) => (i === draft!.index ? draft!.piece : p))
  }

  function outLength(p: Piece): number {
    return (p.endMs - p.startMs) / p.speed
  }

  /** Where each piece sits on the bar: on the source, or in stretch mode one after another. */
  function layout(track: Track): { piece: Piece; left: number; width: number }[] {
    const list = livePieces(track)
    if (!stretchActive) return list.map((piece) => ({ piece, left: piece.startMs, width: piece.endMs - piece.startMs }))
    let at = list[0]?.startMs ?? 0
    return list.map((piece, i) => {
      const left = draft && draft.track === owner(track) && draft.index === i && draft.left !== null ? draft.left : at
      const width = outLength(piece)
      at = left + width
      return { piece, left, width }
    })
  }

  /** Bar length in ms: the source, or in stretch mode whatever comes out longer. */
  const scale = $derived.by(() => {
    const ends = rows.map((r) => {
      const l = layout(r)
      const last = l[l.length - 1]
      return last ? last.left + last.width : 0
    })
    if (drag?.stretch) return Math.max(drag.scale, ...ends)
    if (!stretchActive) return duration
    return Math.max(duration, ...ends)
  })

  function pct(ms: number): string {
    return `${(ms / scale) * 100}%`
  }

  /** Stores a track's pieces; one plain piece goes back to the simple fields. */
  function commitPieces(track: Track, list: Piece[]): void {
    const first = list[0]!
    const last = list[list.length - 1]!
    const plain = list.length === 1 && !first.reverse && first.volume === 1
    const edit: TimeEdit = {
      startMs: first.startMs === 0 ? null : first.startMs,
      endMs: last.endMs >= duration ? null : last.endMs,
      speed: plain ? first.speed : 1,
      pieces: plain ? [] : list,
    }
    if (track === 'audio' && hasVideo && !linked) onAudio(edit)
    else onVideo(edit)
  }

  function updatePiece(track: Track, index: number, patch: Partial<Piece>): void {
    const list = piecesOf(track).map((p, i) => (i === index ? { ...p, ...patch } : p))
    commitPieces(owner(track), list)
  }

  /** The piece at `ms` of the source, or the nearest one. */
  function pieceAt(track: Track, ms: number): number {
    const list = piecesOf(track)
    const inside = list.findIndex((p) => ms >= p.startMs && ms < p.endMs)
    if (inside >= 0) return inside
    let best = 0
    let gap = Infinity
    list.forEach((p, i) => {
      const d = Math.min(Math.abs(ms - p.startMs), Math.abs(ms - p.endMs))
      if (d < gap) {
        gap = d
        best = i
      }
    })
    return best
  }

  /** The piece the speed menu and I / O work on: the selected one, or the one at the playhead. */
  function targetPiece(track: Track): number {
    if (selected && selected.track === owner(track) && selected.index < piecesOf(track).length) return selected.index
    return pieceAt(track, currentMs)
  }

  /** The track the preview follows: the one last touched, or the one that is on. */
  const playTrack = $derived<Track>(
    rows.includes(active) && (active === 'video' ? videoOn : audioOn)
      ? active
      : (rows.find((r) => (r === 'video' ? videoOn : audioOn)) ?? rows[0] ?? 'video'),
  )

  onMount(() => {
    let frame = 0
    const tick = () => {
      const el = element
      if (el) {
        const list = piecesOf(playTrack)
        const now = el.currentTime * 1000
        if (playIndex >= list.length) playIndex = 0
        if (playing) {
          const inside = list.findIndex((p) => now >= p.startMs && now < p.endMs)
          if (inside >= 0 && inside !== playIndex && now < list[playIndex]!.startMs) playIndex = inside
          const piece = list[playIndex]!
          // Past the piece: on to the next one (and round again after the last).
          if (now >= piece.endMs || now < piece.startMs - 50) {
            if (now >= piece.endMs) playIndex = (playIndex + 1) % list.length
            el.currentTime = list[playIndex]!.startMs / 1000
          }
          const p = list[playIndex]!
          el.playbackRate = p.speed
          el.volume = Math.max(0, Math.min(1, p.volume))
          if (el.paused) void el.play().catch(() => (playing = false))
        }
        if (!playing && !el.paused) el.pause()
        currentMs = el.currentTime * 1000
        // Zoomed in and playing: the view pages along with the playhead.
        if (playing && zoom > 1 && !pan && scrub === null) {
          const head = playheadMs(playTrack)
          const share = viewShare(head)
          if (share < 0 || share > 1) viewStart = clampView(head / scale - 0.05 / zoom, zoom)
        }
      }
      frame = requestAnimationFrame(tick)
    }
    frame = requestAnimationFrame(tick)
    return () => {
      cancelAnimationFrame(frame)
      element?.pause()
    }
  })

  // Preview pitch and sound follow the edit; speed and volume follow the piece (tick).
  $effect(() => {
    if (!element) return
    element.preservesPitch = !record
    element.muted = !hasAudio || !audioOn
    if (!playing) {
      const p = piecesOf(playTrack)[pieceAt(playTrack, currentMs)]
      if (p) element.playbackRate = p.speed
    }
  })

  function seek(ms: number): void {
    currentMs = Math.max(0, Math.min(duration, ms))
    playIndex = pieceAt(playTrack, currentMs)
    if (element) element.currentTime = currentMs / 1000
  }

  function time(ms: number): string {
    const seconds = Math.max(0, ms) / 1000
    return `${Math.floor(seconds / 60).toString().padStart(2, '0')}:${(seconds % 60).toFixed(1).padStart(4, '0')}`
  }

  /** Bar position under the pointer, ms; past the right edge it keeps growing. */
  function pointerMs(track: Track, clientX: number, barScale: number, clamp: boolean): number {
    const rect = bars[track]!.getBoundingClientRect()
    const f = (clientX - rect.left) / rect.width
    return Math.round(Math.max(0, clamp ? Math.min(1, f) : f) * barScale)
  }

  /** Where the playhead sits on the bar: in stretch mode on the output time. */
  function playheadMs(track: Track): number {
    if (!stretchActive) return currentMs
    const l = layout(track)
    const i = pieceAt(track, currentMs)
    const at = l[i]
    if (!at) return currentMs
    const p = at.piece
    const inside = Math.max(p.startMs, Math.min(p.endMs, currentMs))
    const offset = p.reverse ? p.endMs - inside : inside - p.startMs
    return at.left + offset / p.speed
  }

  /** The piece under a bar position, by the layout. */
  function pieceAtBar(track: Track, ms: number): number {
    const l = layout(track)
    const i = l.findIndex((x) => ms >= x.left && ms <= x.left + x.width)
    return i >= 0 ? i : -1
  }

  function editable(track: Track): boolean {
    return !follows(track)
  }

  function clampSpeed(v: number): number {
    return Math.round(Math.max(MIN_SPEED, Math.min(MAX_SPEED, v)) * 1000) / 1000
  }

  /** A dragged speed: hundredths, and the menu's values when within 3 %. */
  function dragSpeed(v: number): number {
    const speed = clampSpeed(v)
    const near = SPEEDS.map(Number).find((s) => Math.abs(speed / s - 1) < 0.03)
    return near ?? Math.round(speed * 100) / 100
  }

  /** The source span a piece may grow into: up to its neighbours on the source. */
  function bounds(list: Piece[], index: number): { min: number; max: number } {
    const me = list[index]!
    let min = 0
    let max = duration
    list.forEach((p, i) => {
      if (i === index) return
      if (p.endMs <= me.startMs) min = Math.max(min, p.endMs)
      if (p.startMs >= me.endMs) max = Math.min(max, p.startMs)
    })
    return { min, max }
  }

  function beginDrag(event: PointerEvent, track: Track, index: number, edge: 'start' | 'end'): void {
    if (event.button !== 0 || !editable(track)) return
    event.preventDefault()
    root.focus()
    active = track
    selected = { track: owner(track), index }
    const list = piecesOf(track)
    const piece = list[index]!
    const at = layout(track)[index]!
    const stretch = stretchMode !== event.ctrlKey
    draft = { track: owner(track), index, piece, left: null }
    const button = event.currentTarget as HTMLButtonElement
    button.setPointerCapture(event.pointerId)
    drag = {
      track,
      index,
      edge,
      stretch,
      outEnd: at.left + at.width,
      scale,
      ...bounds(list, index),
      pointerId: event.pointerId,
      button,
    }
  }

  function moveDrag(event: PointerEvent): void {
    if (!drag || !draft || drag.pointerId !== event.pointerId) return
    const p = draft.piece
    const length = p.endMs - p.startMs
    if (drag.stretch) {
      // The opposite edge stays; the length between them sets the speed.
      const point = pointerMs(drag.track, event.clientX, scale, false)
      const at = layout(drag.track)[drag.index]!
      if (drag.edge === 'end') {
        draft = { ...draft, piece: { ...p, speed: dragSpeed(length / Math.max(1, point - at.left)) } }
      } else {
        const speed = dragSpeed(length / Math.max(1, drag.outEnd - point))
        draft = { ...draft, piece: { ...p, speed }, left: drag.outEnd - length / speed }
      }
      return
    }
    const point = pointerMs(drag.track, event.clientX, duration, true)
    if (drag.edge === 'start') {
      const startMs = Math.max(drag.min, Math.min(point, p.endMs - 1))
      draft = { ...draft, piece: { ...p, startMs } }
      seek(startMs)
    } else {
      const endMs = Math.min(drag.max, Math.max(point, p.startMs + 1))
      draft = { ...draft, piece: { ...p, endMs } }
      seek(endMs)
    }
  }

  function endDrag(event: PointerEvent): void {
    if (!drag || !draft || drag.pointerId !== event.pointerId) return
    const { button, pointerId, track, index } = drag
    const piece = draft.piece
    drag = null
    draft = null
    if (button.hasPointerCapture(pointerId)) button.releasePointerCapture(pointerId)
    updatePiece(track, index, piece)
  }

  // ---- pieces: cut, delete, menu ------------------------------------------------

  /** Cuts the piece under the playhead in two (the active track, both when linked). */
  function cut(): void {
    const track = editable(active) ? active : 'video'
    const list = piecesOf(track)
    const index = list.findIndex((p) => currentMs > p.startMs && currentMs < p.endMs)
    const p = list[index]
    const at = Math.round(currentMs)
    if (!p || at - p.startMs < MIN_PIECE || p.endMs - at < MIN_PIECE) return
    const head = { ...p, endMs: at }
    const tail = { ...p, startMs: at }
    // A backwards piece plays its end first: the later half comes first.
    const halves = p.reverse ? [tail, head] : [head, tail]
    commitPieces(owner(track), [...list.slice(0, index), ...halves, ...list.slice(index + 1)])
    selected = { track: owner(track), index: index + (p.reverse ? 0 : 1) }
  }

  function remove(track: Track, index: number): void {
    const list = piecesOf(track)
    if (list.length < 2) return
    commitPieces(owner(track), list.filter((_, i) => i !== index))
    selected = null
    menu = null
  }

  function openMenu(event: MouseEvent, row: Track): void {
    event.preventDefault()
    const bar = pointerMs(row, event.clientX, scale, true)
    const index = pieceAtBar(row, bar)
    if (index < 0) return
    active = row
    selected = { track: owner(row), index }
    menuVolume = null
    // Kept inside the window: the menu is about 200 × 140 px.
    menu = {
      track: owner(row),
      row,
      index,
      x: Math.min(event.clientX, window.innerWidth - 220),
      y: Math.min(event.clientY, window.innerHeight - 160),
    }
  }

  function menuPiece(): Piece | undefined {
    return menu ? piecesOf(menu.track)[menu.index] : undefined
  }

  function onKeydown(event: KeyboardEvent): void {
    if (isEditable(event.target)) return
    const key = shortcutKey(event)
    const track = editable(active) ? active : 'video'
    const plain = !event.ctrlKey && !event.metaKey && !event.altKey
    if (event.code === 'Space') {
      playing = !playing
    } else if (plain && key === 's') {
      cut()
    } else if (event.key === 'Delete' && selected) {
      remove(selected.track, selected.index)
    } else if (event.key === 'Escape' && (menu || selected)) {
      menu = null
      selected = null
    } else if (plain && (key === 'i' || key === 'o')) {
      const list = piecesOf(track)
      const index = targetPiece(track)
      const p = list[index]!
      const { min, max } = bounds(list, index)
      const at = Math.round(currentMs)
      if (key === 'i') updatePiece(track, index, { startMs: Math.max(min, Math.min(at, p.endMs - 1)) })
      else updatePiece(track, index, { endMs: Math.min(max, Math.max(at, p.startMs + 1)) })
    } else {
      return
    }
    event.preventDefault()
    event.stopPropagation()
  }

  function speedChoice(track: Track): string {
    const speed = piecesOf(track)[targetPiece(track)]?.speed ?? 1
    return custom[track] || !(SPEEDS as readonly string[]).includes(String(speed)) ? 'custom' : String(speed)
  }

  function chooseSpeed(track: Track, value: string): void {
    custom[track] = value === 'custom'
    if (!custom[track]) updatePiece(track, targetPiece(track), { speed: Number(value) })
  }

  function commitCustomSpeed(track: Track, input: HTMLInputElement): void {
    const value = evalNumber(input.value)
    const index = targetPiece(track)
    if (Number.isFinite(value)) updatePiece(track, index, { speed: clampSpeed(value) })
    input.value = String(piecesOf(track)[index]?.speed ?? 1)
  }

  /** Short marks inside a piece: backwards, speed, volume. */
  function marks(p: Piece, sound: boolean): string {
    const out: string[] = []
    if (p.reverse) out.push('◀')
    if (p.speed !== 1) out.push(`×${p.speed}`)
    if (sound && p.volume !== 1) out.push(`${Math.round(p.volume * 100)}%`)
    return out.join(' ')
  }

  /** Gaps between pieces on the source (normal mode), to shade. */
  function gaps(track: Track): { from: number; to: number }[] {
    const sorted = [...livePieces(track)].sort((a, b) => a.startMs - b.startMs)
    const out: { from: number; to: number }[] = []
    let at = 0
    for (const p of sorted) {
      if (p.startMs > at) out.push({ from: at, to: p.startMs })
      at = Math.max(at, p.endMs)
    }
    if (at < scale) out.push({ from: at, to: scale })
    return out
  }

  // ---- zoom and ruler -------------------------------------------------------------

  /** Where `ms` sits across the visible part of a lane, 0..1 inside the view. */
  function viewShare(ms: number): number {
    return (ms / scale - viewStart) * zoom
  }

  /** The shortest view: a fifth of a second, or the whole bar if shorter. */
  const maxZoom = $derived(Math.max(1, scale / 200))

  function clampView(start: number, z: number): number {
    return Math.max(0, Math.min(1 - 1 / z, start))
  }

  // A new file starts zoomed out, with nothing selected.
  $effect(() => {
    void durationMs
    zoom = 1
    viewStart = 0
    selected = null
    menu = null
  })
  $effect(() => {
    if (zoom > maxZoom) {
      zoom = maxZoom
      viewStart = clampView(viewStart, zoom)
    }
  })

  /** Wheel zooms around the cursor; Shift (or a sideways wheel) scrolls. */
  function onWheel(event: WheelEvent): void {
    if (!ruler || (event.target as Element).closest('.side, .controls, .menu')) return
    event.preventDefault()
    const rect = ruler.getBoundingClientRect()
    const sideways = event.shiftKey || Math.abs(event.deltaX) > Math.abs(event.deltaY)
    if (sideways) {
      const delta = event.shiftKey ? event.deltaY || event.deltaX : event.deltaX
      viewStart = clampView(viewStart + delta / rect.width / zoom, zoom)
      return
    }
    const f = Math.max(0, Math.min(1, (event.clientX - rect.left) / rect.width))
    const anchor = viewStart + f / zoom
    const next = Math.max(1, Math.min(maxZoom, zoom * Math.exp(-event.deltaY * 0.0015)))
    zoom = next
    viewStart = clampView(anchor - f / next, next)
  }

  function panDown(event: PointerEvent): void {
    if (event.button !== 1 || !ruler) return
    event.preventDefault()
    ;(event.currentTarget as Element).setPointerCapture(event.pointerId)
    pan = { pointerId: event.pointerId, x: event.clientX, start: viewStart }
  }

  function panMove(event: PointerEvent): void {
    if (!pan || pan.pointerId !== event.pointerId || !ruler) return
    const width = ruler.getBoundingClientRect().width
    viewStart = clampView(pan.start - (event.clientX - pan.x) / width / zoom, zoom)
  }

  function panUp(event: PointerEvent): void {
    if (pan?.pointerId === event.pointerId) pan = null
  }

  // The middle button would start Chromium's autoscroll.
  function blockAutoscroll(event: MouseEvent): void {
    if (event.button === 1) event.preventDefault()
  }

  /** Bar position under the pointer on the ruler, ms. */
  function rulerMs(clientX: number): number {
    const rect = ruler!.getBoundingClientRect()
    const f = Math.max(0, Math.min(1, (clientX - rect.left) / rect.width))
    return (viewStart + f / zoom) * scale
  }

  function scrubDown(event: PointerEvent): void {
    if (event.button !== 0 || stretchActive) return
    event.preventDefault()
    root.focus()
    ;(event.currentTarget as Element).setPointerCapture(event.pointerId)
    scrub = event.pointerId
    seek(rulerMs(event.clientX))
  }

  function scrubMove(event: PointerEvent): void {
    if (scrub === event.pointerId) seek(rulerMs(event.clientX))
  }

  function scrubUp(event: PointerEvent): void {
    if (scrub === event.pointerId) scrub = null
  }

  /** Ruler ticks for the visible part: a label about every 90 px, minor ticks between. */
  const ticks = $derived.by(() => {
    const span = scale / zoom
    const from = viewStart * scale
    const wanted = (span * 90) / Math.max(100, rulerWidth)
    const STEPS = [10, 20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 15000, 30000, 60000, 120000, 300000, 600000, 1800000]
    const step = STEPS.find((s) => s >= wanted) ?? STEPS[STEPS.length - 1]!
    const minor = step % 5 === 0 ? step / 5 : step / 2
    const list: { ms: number; major: boolean; share: number }[] = []
    for (let ms = Math.floor(from / minor) * minor; ms <= from + span; ms += minor) {
      if (ms < 0) continue
      const share = viewShare(ms)
      if (share < -0.001 || share > 1.001) continue
      list.push({ ms, major: Math.round(ms) % step === 0, share })
    }
    return { list, step }
  })

  function tickLabel(ms: number, step: number): string {
    const minutes = Math.floor(ms / 60000)
    const seconds = (ms % 60000) / 1000
    const digits = step >= 1000 ? 0 : step >= 100 ? 1 : 2
    return `${minutes}:${seconds.toFixed(digits).padStart(digits ? 3 + digits : 2, '0')}`
  }
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key === 'Control') ctrlHeld = true
  }}
  onkeyup={(e) => {
    if (e.key === 'Control') ctrlHeld = false
  }}
  onblur={() => (ctrlHeld = false)}
  onpointermove={(e) => {
    // Ctrl released outside the window never sends keyup; pointers carry the truth.
    ctrlHeld = e.ctrlKey
  }}
  onpointerdown={(e) => {
    if (menu && !(e.target as Element).closest('.menu')) menu = null
  }}
/>

{#snippet speedPicker(track: Track)}
  {@const choice = speedChoice(track)}
  <Dropdown
    label={t('timeline.speed')}
    value={choice}
    options={[
      ...SPEEDS.map((s) => ({ value: s as string, label: t('timeline.speedValue', { speed: s }) })),
      { value: 'custom', label: t('timeline.customSpeed') },
    ]}
    onChange={(v) => chooseSpeed(track, v)}
  />
  {#if choice === 'custom'}
    <input class="field custom" type="text" inputmode="decimal" use:numeric min="0.25" max="4" step="0.05" value={piecesOf(track)[targetPiece(track)]?.speed ?? 1} aria-label={t('timeline.customSpeed')} onchange={(e) => commitCustomSpeed(track, e.currentTarget)} />
  {/if}
{/snippet}

<!-- Keyboard: Space play/pause, S cut, Del delete the piece, I/O set start/end of the piece. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div class="timeline" class:stretching={stretchActive} role="group" aria-label={t('timeline.label')} tabindex="0" bind:this={root} onkeydown={onKeydown} onwheel={onWheel} onpointerdowncapture={panDown} onpointermove={panMove} onpointerup={panUp} onpointercancel={panUp} onmousedown={blockAutoscroll}>
  <div class="controls">
    <button class="btn" onclick={() => (playing = !playing)}>{playing ? t('timeline.pause') : t('timeline.play')}</button>
    <span>{t('timeline.position', { current: time(currentMs), duration: time(duration) })}</span>
    <button class="btn" title={t('timeline.cutTip')} onclick={() => {
      root.focus()
      cut()
    }}>{t('timeline.cut')}</button>
    <button
      class="btn stretch-toggle"
      class:primary={stretchActive}
      aria-pressed={stretchMode}
      title={t('timeline.stretchTip')}
      onclick={() => (stretchMode = !stretchMode)}
    >
      {t('timeline.stretch')}
    </button>
  </div>
  <div class="tracks">
    <span></span>
    <div
      class="ruler"
      bind:this={ruler}
      bind:clientWidth={rulerWidth}
      role="slider"
      tabindex="-1"
      aria-label={t('timeline.ruler')}
      aria-valuenow={Math.round(currentMs)}
      onpointerdown={scrubDown}
      onpointermove={scrubMove}
      onpointerup={scrubUp}
      onpointercancel={scrubUp}
    >
      {#each ticks.list as tick (tick.ms)}
        <span class="tick" class:major={tick.major} style:left="{tick.share * 100}%">
          {#if tick.major}<span class="tick-label">{tickLabel(tick.ms, ticks.step)}</span>{/if}
        </span>
      {/each}
      {#if viewShare(playheadMs(playTrack)) >= 0 && viewShare(playheadMs(playTrack)) <= 1}
        <span class="ruler-head" style:left="{viewShare(playheadMs(playTrack)) * 100}%"></span>
      {/if}
    </div>
    <span class="zoom muted">{zoom > 1.01 ? `×${zoom < 10 ? zoom.toFixed(1) : Math.round(zoom)}` : ''}</span>
    {#each rows as track (track)}
      {@const on = track === 'video' ? videoOn : audioOn}
      {@const placed = layout(track)}
      {@const sound = track === 'audio'}
      <label class="check name" title={t(`timeline.${track}OnTip`)}>
        <input type="checkbox" checked={on} onchange={(e) => onToggle(track, e.currentTarget.checked)} />
        {t(`timeline.${track}Track`)}
      </label>
      <div class="lane">
        <!-- Click to seek, pick the track and the piece; right click for the piece menu. -->
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div
          class="track"
          class:off={!on}
          class:active={track === active && rows.length > 1}
          class:locked={!editable(track)}
          onclick={(event) => {
            active = track
            const target = event.target as Element
            if (target.closest('.handle')) return
            const bar = pointerMs(track, event.clientX, scale, true)
            const index = pieceAtBar(track, bar)
            selected = index >= 0 ? { track: owner(track), index } : null
            if (!stretchActive) seek(bar)
          }}
          oncontextmenu={(event) => openMenu(event, track)}
        >
          <div class="content" bind:this={bars[track]} style:width="{zoom * 100}%" style:left="{-viewStart * zoom * 100}%">
            {#if track === 'video' && strip.length > 0}
              <div class="strip" style:width={pct(duration)}>
                {#each strip as src, i (i)}
                  {#if src}<img class="thumb" src={fileUrl(src)} alt="" draggable="false" />{:else}<span class="thumb"></span>{/if}
                {/each}
              </div>
            {/if}
            {#if !stretchActive}
              {#each gaps(track) as g (g.from)}
                <div class="shade" style:left={pct(g.from)} style:width={pct(g.to - g.from)}></div>
              {/each}
            {:else}
              <div class="shade" style:left="0" style:width={pct(placed[0]?.left ?? 0)}></div>
              <div class="shade" style:left={pct((placed.at(-1)?.left ?? 0) + (placed.at(-1)?.width ?? 0))} style:right="0"></div>
            {/if}
            {#each placed as at, i (i)}
              {@const mark = marks(at.piece, sound || !hasVideo)}
              <div
                class="piece"
                class:selected={selected?.track === owner(track) && selected.index === i}
                class:reversed={at.piece.reverse}
                style:left={pct(at.left)}
                style:width={pct(at.width)}
              >
                {#if mark}<span class="mark">{mark}</span>{/if}
              </div>
            {/each}
            <div class="playhead" style:left={pct(playheadMs(track))}></div>
            {#if editable(track)}
              {#each placed as at, i (i)}
                {#each ['start', 'end'] as const as edge (edge)}
                  <button
                    class="handle"
                    class:inner={edge === 'start' ? i > 0 : i < placed.length - 1}
                    style:left={pct(edge === 'start' ? at.left : at.left + at.width)}
                    aria-label={t(edge === 'start' ? 'timeline.startHandle' : 'timeline.endHandle')}
                    onpointerdown={(event) => beginDrag(event, track, i, edge)}
                    onpointermove={moveDrag}
                    onpointerup={endDrag}
                    onpointercancel={endDrag}
                    onlostpointercapture={endDrag}
                  ></button>
                {/each}
              {/each}
            {/if}
          </div>
        </div>
      </div>
      <div class="side">
        {#if editable(track)}
          {@render speedPicker(track)}
        {/if}
        {#if track === 'audio' && hasVideo}
          <label class="check" title={t('timeline.linkTip')}>
            <input type="checkbox" checked={linked} onchange={(e) => onAudio(e.currentTarget.checked ? null : { ...video })} />
            {t('timeline.link')}
          </label>
        {/if}
        <span class="len muted">{time(placed.reduce((sum, at) => sum + outLength(at.piece), 0))}</span>
      </div>
    {/each}
  </div>
  <div class="bounds muted">{t(stretchActive ? 'timeline.stretchHint' : 'timeline.mediaHint')}</div>

  {#if menu}
    {@const p = menuPiece()}
    {#if p}
      {@const count = piecesOf(menu.track).length}
      {@const sound = menu.row === 'audio'}
      <div class="menu well" class:flip={menu.x + 380 > window.innerWidth} style:left="{menu.x}px" style:top="{menu.y}px" role="menu">
        <button role="menuitem" class="danger" disabled={count < 2} title={count < 2 ? t('timeline.menu.lastPiece') : ''} onclick={() => remove(menu!.track, menu!.index)}>
          {t('timeline.menu.delete')}
        </button>
        <button role="menuitemcheckbox" aria-checked={p.reverse} onclick={() => {
          updatePiece(menu!.track, menu!.index, { reverse: !p.reverse })
          menu = null
        }}>
          <span class="tick-box">{p.reverse ? '✓' : ''}</span>{t('timeline.menu.reverse')}
        </button>
        <button role="menuitem" disabled={p.speed === 1} onclick={() => {
          updatePiece(menu!.track, menu!.index, { speed: 1 })
          menu = null
        }}>
          {t('timeline.menu.normalSpeed')}
        </button>
        {#if sound}
          <div class="volume-item" role="menuitem" tabindex="-1">
            <span>{t('timeline.menu.volume', { value: menuVolume ?? Math.round(p.volume * 100) })}</span>
            <span class="flyout well">
              <input
                type="range"
                min="0"
                max="100"
                value={menuVolume ?? Math.round(p.volume * 100)}
                aria-label={t('timeline.menu.volumeLabel')}
                oninput={(e) => (menuVolume = Number(e.currentTarget.value))}
                onchange={(e) => {
                  updatePiece(menu!.track, menu!.index, { volume: Number(e.currentTarget.value) / 100 })
                  menuVolume = null
                }}
              />
            </span>
          </div>
        {/if}
      </div>
    {/if}
  {/if}
</div>

<style>
  .timeline { --text-1: var(--ink-plate); --text-2: #3b3834; --text-3: var(--steel-1); display: grid; gap: var(--grid-gap); padding: var(--grid-gap); color: var(--ink-plate); background: var(--tx-plate) 0 0 / 256px 256px var(--steel-3); border-top: var(--beam) solid transparent; border-image: var(--tx-beam-h) 10 0 0 0 / var(--beam) 0 0 0 repeat; }
  .timeline:focus-visible { outline: 1px solid var(--accent); outline-offset: -1px; }
  .controls { display: flex; align-items: center; flex-wrap: wrap; gap: var(--grid-gap); font-size: var(--fs-sm); }
  .stretch-toggle { margin-left: auto; }
  .tracks { display: grid; grid-template-columns: auto 1fr auto; align-items: end; column-gap: var(--grid-gap); row-gap: 6px; }
  .name, .bounds, .side { font-size: var(--fs-sm); }
  .name, .side { height: 36px; }
  .check { display: inline-flex; align-items: center; gap: 4px; }
  .side { display: flex; align-items: center; gap: var(--grid-gap); }
  .custom { width: 5em; }
  .len { min-width: 4.5em; text-align: end; font-variant-numeric: tabular-nums; }
  .lane { position: relative; }
  .track { position: relative; height: 36px; overflow: hidden; background: var(--tx-well) 0 0 / 128px 128px var(--well-0); border: 0; box-shadow: var(--sunken); cursor: pointer; }
  .track.active { box-shadow: var(--sunken), inset 0 0 0 1px var(--hazard); }
  .track.off { opacity: 0.35; }
  /* Everything on a track lives in the content: the whole bar, scaled by the zoom. */
  .content { position: absolute; inset-block: 0; }
  .ruler { position: relative; height: 22px; overflow: hidden; background: var(--tx-well) 0 0 / 128px 128px var(--well-0); box-shadow: var(--sunken); cursor: col-resize; touch-action: none; }
  .tick { position: absolute; bottom: 0; width: 1px; height: 5px; background: var(--lcd-faint); pointer-events: none; }
  .tick.major { height: 9px; background: var(--lcd-dim); }
  .tick-label { position: absolute; bottom: 9px; left: 3px; color: var(--lcd-dim); font-size: var(--fs-2xs); line-height: 12px; font-variant-numeric: tabular-nums; white-space: nowrap; }
  /* The playhead's flag on the ruler. */
  .ruler-head { position: absolute; top: 0; bottom: 0; width: 2px; margin-left: -1px; background: var(--hazard); pointer-events: none; }
  .ruler-head::before { content: ''; position: absolute; top: 0; left: -4px; border-inline: 5px solid transparent; border-top: 6px solid var(--hazard); }
  .zoom { align-self: center; font-size: var(--fs-xs); font-variant-numeric: tabular-nums; }
  .strip { position: absolute; inset-block: 0; left: 0; display: flex; pointer-events: none; }
  .thumb { flex: 1; min-width: 0; height: 100%; object-fit: cover; }
  .shade { position: absolute; inset-block: 0; background: var(--scrim-1); pointer-events: none; }
  /* A piece: a frame on the bar; the selected one is lit. */
  .piece { position: absolute; inset-block: 0; box-sizing: border-box; border: 2px solid var(--accent); pointer-events: none; }
  .piece.selected { border-color: var(--hazard); box-shadow: inset 0 0 0 1px var(--hazard-ink), inset 0 0 0 40px color-mix(in srgb, var(--hazard) 12%, transparent); }
  .piece.reversed { background-image: repeating-linear-gradient(-45deg, transparent 0 6px, color-mix(in srgb, var(--well-0) 35%, transparent) 6px 8px); }
  .track.locked .piece { border-style: dashed; }
  .mark { position: absolute; top: 2px; left: 4px; padding: 0 4px; background: var(--well-0); color: var(--hazard); font-size: var(--fs-2xs); font-weight: 700; line-height: 14px; white-space: nowrap; font-variant-numeric: tabular-nums; }
  /* The timeline is a plate (dark ink), the track a well: the playhead reads as a pale needle there. */
  .playhead { position: absolute; inset-block: 0; width: 2px; background: var(--lcd-text); box-shadow: 0 0 0 1px var(--steel-0); pointer-events: none; }
  .handle { position: absolute; top: 0; height: 100%; width: 10px; transform: translateX(-50%); padding: 0; border: 0; background: var(--hazard); box-shadow: inset 1px 1px 0 #fff0a8, inset -1px -1px 0 #9a7810, 0 0 0 1px var(--hazard-ink); cursor: ew-resize; touch-action: none; }
  /* Where two pieces meet the handles are narrower, so both stay grabbable. */
  .handle.inner { width: 6px; }
  /* Stretch mode: round handles, as on the canvas. */
  .stretching .handle { top: 50%; width: 14px; height: 14px; border-radius: 50%; transform: translate(-50%, -50%); box-shadow: 0 0 0 2px var(--surface-1); }
  /* The piece menu, the same as the PDF Editor's page menu. */
  .menu { position: fixed; z-index: 20; display: flex; flex-direction: column; min-width: 190px; padding: 3px; background-color: var(--well-0); box-shadow: var(--sunken), 0 0 0 1px var(--steel-0), var(--shadow-3); font-size: var(--fs-sm); }
  .menu button, .volume-item { position: relative; display: flex; align-items: center; gap: 6px; padding: 5px 10px; border: 0; background: none; color: var(--lcd-text); text-align: start; cursor: pointer; }
  .menu button:hover:not(:disabled), .volume-item:hover, .volume-item:focus-within { background: var(--well-3); box-shadow: inset 3px 0 0 var(--hazard); color: var(--text-bright); }
  .menu button:disabled { color: var(--lcd-faint); cursor: default; }
  .menu .danger:not(:disabled) { color: var(--danger); }
  .tick-box { width: 1em; color: var(--hazard); }
  /* The volume slider flies out to the right while the item is hovered. */
  .flyout { position: absolute; left: 100%; top: -3px; display: none; padding: 8px 10px; background-color: var(--well-0); box-shadow: var(--sunken), 0 0 0 1px var(--steel-0), var(--shadow-3); }
  .volume-item:hover .flyout, .volume-item:focus-within .flyout { display: block; }
  /* Near the right edge of the window it flies out to the left instead. */
  .flip .flyout { left: auto; right: 100%; }
  .flyout input { width: 140px; }
</style>

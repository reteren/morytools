<script lang="ts">
  // Timeline for video and audio in Crop & Stretch (docs/tools/crop-stretch.md,
  // "Таймлайн"): a row per track with its own start / end handles and speed,
  // a switch to drop it, and the audio either following the video or cut on
  // its own. Plays through the page's <video> / <audio> element.
  //
  // Time stretch mode (button or held Ctrl): the handles change the speed
  // instead of the cut, and the selection shows the length that comes out.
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
  import type { TimeEdit } from '../types'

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
  let root: HTMLDivElement
  const bars: Partial<Record<Track, HTMLDivElement>> = {}
  let currentMs = $state(0)
  let playing = $state(false)
  let active = $state<Track>('video')
  let custom = $state<Record<Track, boolean>>({ video: false, audio: false })
  let stretchMode = $state(false)
  let ctrlHeld = $state(false)
  // Raw: replaced whole, never mutated in place.
  let drag = $state.raw<{
    track: Track
    edge: 'start' | 'end'
    stretch: boolean
    /** Stretch: the output end at the start of the drag (pinned by the start handle). */
    outEnd: number
    /** Bar scale at the start of the drag, ms per bar width. */
    scale: number
    pointerId: number
    button: HTMLButtonElement
  } | null>(null)
  let draft = $state<{ track: Track; start: number; end: number; speed: number; left: number } | null>(null)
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
    return linked && track === 'audio'
  }

  /** The source piece, its speed and where the selection starts on the bar. */
  function span(track: Track): { start: number; end: number; speed: number; left: number } {
    if (draft && (draft.track === track || follows(track))) return draft
    const e = editOf(track)
    const start = e.startMs ?? 0
    return { start, end: e.endMs ?? duration, speed: e.speed, left: start }
  }

  function outLength(s: { start: number; end: number; speed: number }): number {
    return (s.end - s.start) / s.speed
  }

  /** Bar length in ms: the source, or in stretch mode whatever comes out longer. */
  const scale = $derived.by(() => {
    if (drag?.stretch && draft) return Math.max(drag.scale, draft.left + outLength(draft))
    if (!stretchActive) return duration
    return Math.max(duration, ...rows.map((r) => span(r).start + outLength(span(r))))
  })

  function pct(ms: number): string {
    return `${(ms / scale) * 100}%`
  }

  /** Where `ms` sits across the visible part of a lane, 0..1 inside the view. */
  function viewShare(ms: number): number {
    return (ms / scale - viewStart) * zoom
  }

  /** The shortest view: a fifth of a second, or the whole bar if shorter. */
  const maxZoom = $derived(Math.max(1, scale / 200))

  function clampView(start: number, z: number): number {
    return Math.max(0, Math.min(1 - 1 / z, start))
  }

  // A new file starts zoomed out; a shorter bar may need less zoom.
  $effect(() => {
    void durationMs
    zoom = 1
    viewStart = 0
  })
  $effect(() => {
    if (zoom > maxZoom) {
      zoom = maxZoom
      viewStart = clampView(viewStart, zoom)
    }
  })

  /** Wheel zooms around the cursor; Shift (or a sideways wheel) scrolls. */
  function onWheel(event: WheelEvent): void {
    if (!ruler || (event.target as Element).closest('.side, .controls')) return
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

  function commit(track: Track, patch: Partial<TimeEdit>): void {
    if (track === 'audio' && hasVideo && !linked) onAudio({ ...editOf('audio'), ...patch })
    else onVideo({ ...video, ...patch })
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
        const { start, end } = span(playTrack)
        const now = el.currentTime * 1000
        if (playing && (now >= end || now < start - 50)) el.currentTime = start / 1000
        if (playing && el.paused) void el.play().catch(() => (playing = false))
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

  // Preview speed, pitch and sound follow the edit.
  $effect(() => {
    if (!element) return
    element.playbackRate = span(playTrack).speed
    element.preservesPitch = !record
    element.muted = !hasAudio || !audioOn
  })

  function seek(ms: number): void {
    currentMs = Math.max(0, Math.min(duration, ms))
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
    const s = span(track)
    const inside = Math.max(s.start, Math.min(s.end, currentMs))
    return s.left + (inside - s.start) / s.speed
  }

  function editable(track: Track): boolean {
    return !follows(track) || !hasVideo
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

  function beginDrag(event: PointerEvent, track: Track, edge: 'start' | 'end'): void {
    if (event.button !== 0 || !editable(track)) return
    event.preventDefault()
    root.focus()
    active = track
    const s = span(track)
    const stretch = stretchMode !== event.ctrlKey
    draft = { track, ...s }
    const button = event.currentTarget as HTMLButtonElement
    button.setPointerCapture(event.pointerId)
    drag = { track, edge, stretch, outEnd: s.left + outLength(s), scale, pointerId: event.pointerId, button }
  }

  function moveDrag(event: PointerEvent): void {
    if (!drag || !draft || drag.pointerId !== event.pointerId) return
    if (drag.stretch) {
      // The opposite edge stays; the length between them sets the speed.
      const point = pointerMs(drag.track, event.clientX, scale, false)
      const piece = draft.end - draft.start
      if (drag.edge === 'end') {
        const speed = dragSpeed(piece / Math.max(1, point - draft.left))
        draft = { ...draft, speed }
      } else {
        const speed = dragSpeed(piece / Math.max(1, drag.outEnd - point))
        draft = { ...draft, speed, left: drag.outEnd - piece / speed }
      }
      return
    }
    const point = pointerMs(drag.track, event.clientX, duration, true)
    if (drag.edge === 'start') draft = { ...draft, start: Math.min(point, draft.end - 1), left: Math.min(point, draft.end - 1) }
    else draft = { ...draft, end: Math.max(point, draft.start + 1) }
    seek(drag.edge === 'start' ? draft.start : draft.end)
  }

  function endDrag(event: PointerEvent): void {
    if (!drag || !draft || drag.pointerId !== event.pointerId) return
    const { button, pointerId, track, stretch } = drag
    const { start, end, speed } = draft
    drag = null
    draft = null
    if (button.hasPointerCapture(pointerId)) button.releasePointerCapture(pointerId)
    if (stretch) commit(track, { speed })
    else commit(track, { startMs: start === 0 ? null : start, endMs: end === duration ? null : end })
  }

  function onKeydown(event: KeyboardEvent): void {
    if (isEditable(event.target)) return
    const key = shortcutKey(event)
    const track = editable(active) ? active : 'video'
    const { start, end } = span(track)
    if (event.code === 'Space') {
      playing = !playing
    } else if (key === 'i') {
      commit(track, { startMs: Math.min(Math.round(currentMs), end - 1) || null })
    } else if (key === 'o') {
      const at = Math.max(Math.round(currentMs), start + 1)
      commit(track, { endMs: at >= duration ? null : at })
    } else {
      return
    }
    event.preventDefault()
    event.stopPropagation()
  }

  // The middle button would start Chromium's autoscroll.
  function blockAutoscroll(event: MouseEvent): void {
    if (event.button === 1) event.preventDefault()
  }

  function speedChoice(track: Track): string {
    const speed = editOf(track).speed
    return custom[track] || !(SPEEDS as readonly string[]).includes(String(speed)) ? 'custom' : String(speed)
  }

  function chooseSpeed(track: Track, value: string): void {
    custom[track] = value === 'custom'
    if (!custom[track]) commit(track, { speed: Number(value) })
  }

  function commitCustomSpeed(track: Track, input: HTMLInputElement): void {
    const value = evalNumber(input.value)
    if (Number.isFinite(value)) commit(track, { speed: clampSpeed(value) })
    input.value = String(editOf(track).speed)
  }

  /** Length that comes out against the source piece, when not 100 %. */
  function stretchPercent(track: Track): string | null {
    const percent = Math.round(100 / span(track).speed)
    return percent === 100 ? null : `${percent}%`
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
    <input class="field custom" type="text" inputmode="decimal" use:numeric min="0.25" max="4" step="0.05" value={editOf(track).speed} aria-label={t('timeline.customSpeed')} onchange={(e) => commitCustomSpeed(track, e.currentTarget)} />
  {/if}
{/snippet}

<!-- Keyboard: Space play/pause, I/O set start/end of the active track. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div class="timeline" class:stretching={stretchActive} role="group" aria-label={t('timeline.label')} tabindex="0" bind:this={root} onkeydown={onKeydown} onwheel={onWheel} onpointerdowncapture={panDown} onpointermove={panMove} onpointerup={panUp} onpointercancel={panUp} onmousedown={blockAutoscroll}>
  <div class="controls">
    <button class="btn" onclick={() => (playing = !playing)}>{playing ? t('timeline.pause') : t('timeline.play')}</button>
    <span>{t('timeline.position', { current: time(currentMs), duration: time(duration) })}</span>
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
      {@const s = span(track)}
      {@const out = outLength(s)}
      {@const percent = stretchPercent(track)}
      {@const left = stretchActive ? s.left : s.start}
      {@const width = stretchActive ? out : s.end - s.start}
      <label class="check name" title={t(`timeline.${track}OnTip`)}>
        <input type="checkbox" checked={on} onchange={(e) => onToggle(track, e.currentTarget.checked)} />
        {t(`timeline.${track}Track`)}
      </label>
      <div class="lane">
        {#if percent}
          {#if viewShare(left + width / 2) >= 0 && viewShare(left + width / 2) <= 1}
            <span class="percent" style:left="{viewShare(left + width / 2) * 100}%">{percent}</span>
          {/if}
        {/if}
        <!-- Click to seek and pick the track I/O work on. -->
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div
          class="track"
          class:off={!on}
          class:active={track === active && rows.length > 1}
          class:locked={!editable(track)}
          onclick={(event) => {
            active = track
            if (!stretchActive && (event.target === bars[track] || (event.target as Element).classList.contains('thumb'))) {
              seek(pointerMs(track, event.clientX, duration, true))
            }
          }}
        >
          <div class="content" bind:this={bars[track]} style:width="{zoom * 100}%" style:left="{-viewStart * zoom * 100}%">
          {#if track === 'video' && strip.length > 0}
            <div class="strip" style:width={pct(duration)}>
              {#each strip as src, i (i)}
                {#if src}<img class="thumb" src={fileUrl(src)} alt="" draggable="false" />{:else}<span class="thumb"></span>{/if}
              {/each}
            </div>
          {/if}
          <div class="shade" style:left="0" style:width={pct(left)}></div>
          <div class="shade" style:left={pct(left + width)} style:right="0"></div>
          <div class="selection" style:left={pct(left)} style:width={pct(width)}></div>
          <div class="playhead" style:left={pct(playheadMs(track))}></div>
          {#if editable(track)}
            {#each ['start', 'end'] as const as edge (edge)}
              <button
                class="handle"
                style:left={pct(edge === 'start' ? left : left + width)}
                aria-label={t(edge === 'start' ? 'timeline.startHandle' : 'timeline.endHandle')}
                onpointerdown={(event) => beginDrag(event, track, edge)}
                onpointermove={moveDrag}
                onpointerup={endDrag}
                onpointercancel={endDrag}
                onlostpointercapture={endDrag}
              ></button>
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
        <span class="len muted">{time(out)}</span>
      </div>
    {/each}
  </div>
  <div class="bounds muted">{t(stretchActive ? 'timeline.stretchHint' : 'timeline.mediaHint')}</div>
</div>

<style>
  .timeline { --text-1: var(--ink-plate); --text-2: #3b3834; --text-3: var(--steel-1); display: grid; gap: var(--grid-gap); padding: var(--grid-gap); color: var(--ink-plate); background: var(--tx-plate) 0 0 / 256px 256px var(--steel-3); border-top: var(--beam) solid transparent; border-image: var(--tx-beam-h) 5 0 0 0 / var(--beam) 0 0 0 repeat; }
  .timeline:focus-visible { outline: 1px solid var(--accent); outline-offset: -1px; }
  .controls { display: flex; align-items: center; flex-wrap: wrap; gap: var(--grid-gap); font-size: var(--fs-sm); }
  .stretch-toggle { margin-left: auto; }
  /* Row gap leaves room for the stretch percentage above each track. */
  .tracks { display: grid; grid-template-columns: auto 1fr auto; align-items: end; column-gap: var(--grid-gap); row-gap: 6px; }
  .name, .bounds, .side { font-size: var(--fs-sm); }
  .name, .side { height: 36px; }
  .check { display: inline-flex; align-items: center; gap: 4px; }
  .side { display: flex; align-items: center; gap: var(--grid-gap); }
  .custom { width: 5em; }
  .len { min-width: 4.5em; text-align: end; font-variant-numeric: tabular-nums; }
  .lane { position: relative; padding-top: 18px; }
  .percent {
    position: absolute;
    top: 0;
    transform: translateX(-50%);
    padding: 0 6px;
    background: var(--well-0);
    box-shadow: inset 0 0 0 1px var(--steel-0);
    color: var(--hazard);
    font-size: var(--fs-xs);
    font-weight: 600;
    line-height: 16px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    pointer-events: none;
  }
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
  .selection { position: absolute; inset-block: 0; box-sizing: border-box; border: 2px solid var(--accent); pointer-events: none; }
  .track.locked .selection { border-style: dashed; }
  /* The timeline is a plate (dark ink), the track a well: the playhead reads as a pale needle there. */
  .playhead { position: absolute; inset-block: 0; width: 2px; background: var(--lcd-text); box-shadow: 0 0 0 1px var(--steel-0); pointer-events: none; }
  .handle { position: absolute; top: 0; height: 100%; width: 10px; transform: translateX(-50%); padding: 0; border: 0; background: var(--hazard); box-shadow: inset 1px 1px 0 #fff0a8, inset -1px -1px 0 #9a7810, 0 0 0 1px var(--hazard-ink); cursor: ew-resize; touch-action: none; }
  /* Stretch mode: round handles, as on the canvas. */
  .stretching .handle { top: 50%; width: 14px; height: 14px; border-radius: 50%; transform: translate(-50%, -50%); box-shadow: 0 0 0 2px var(--surface-1); }
</style>

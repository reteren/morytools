<script lang="ts">
  // Timeline for video and audio in Crop & Stretch (docs/tools/crop-stretch.md,
  // "Таймлайн"): a row per track with its own start / end handles and speed,
  // a switch to drop it, and the audio either following the video or cut on
  // its own. Plays through the page's <video> / <audio> element.
  //
  // Time stretch mode (button or held Ctrl): the handles change the speed
  // instead of the cut, and the selection shows the length that comes out.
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
<div class="timeline" class:stretching={stretchActive} role="group" aria-label={t('timeline.label')} tabindex="0" bind:this={root} onkeydown={onKeydown}>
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
          <span class="percent" style:left="{((left + width / 2) / scale) * 100}%">{percent}</span>
        {/if}
        <!-- Click to seek and pick the track I/O work on. -->
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div
          class="track"
          class:off={!on}
          class:active={track === active && rows.length > 1}
          class:locked={!editable(track)}
          bind:this={bars[track]}
          onclick={(event) => {
            active = track
            if (!stretchActive && (event.target === bars[track] || (event.target as Element).classList.contains('thumb'))) {
              seek(pointerMs(track, event.clientX, duration, true))
            }
          }}
        >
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

<script lang="ts">
  // Timeline for video and audio in Crop & Stretch (docs/tools/crop-stretch.md,
  // "Таймлайн"): a row per track with its own start / end handles and speed,
  // a switch to drop it, and the audio either following the video or cut on
  // its own. Plays through the page's <video> / <audio> element.
  import { onMount } from 'svelte'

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

  const speeds = [0.25, 0.5, 1, 2, 4]
  let root: HTMLDivElement
  const bars: Partial<Record<Track, HTMLDivElement>> = {}
  let currentMs = $state(0)
  let playing = $state(false)
  let active = $state<Track>('video')
  let custom = $state<Record<Track, boolean>>({ video: false, audio: false })
  let drag: { track: Track; edge: 'start' | 'end'; pointerId: number; button: HTMLButtonElement } | null = null
  let draft = $state<{ track: Track; start: number; end: number } | null>(null)

  const duration = $derived(Math.max(1, durationMs))
  // Audio files have one row, labelled audio but edited as the main track.
  const rows = $derived<Track[]>(hasVideo ? (hasAudio ? ['video', 'audio'] : ['video']) : ['audio'])
  const linked = $derived(!hasVideo || audio === null)

  function editOf(track: Track): TimeEdit {
    return track === 'audio' && hasVideo && audio ? audio : video
  }

  function span(track: Track): { start: number; end: number } {
    if (draft && (draft.track === track || (linked && track === 'audio'))) return draft
    const e = editOf(track)
    return { start: e.startMs ?? 0, end: e.endMs ?? duration }
  }

  function commit(track: Track, patch: Partial<TimeEdit>): void {
    if (track === 'audio' && hasVideo && !linked) onAudio({ ...editOf('audio'), ...patch })
    else onVideo({ ...video, ...patch })
  }

  /** The track the preview follows: the one last touched, or the one that is on. */
  const playTrack = $derived<Track>(
    rows.includes(active) && (active === 'video' ? videoOn : audioOn) ? active : (rows.find((r) => (r === 'video' ? videoOn : audioOn)) ?? rows[0] ?? 'video'),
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
    element.playbackRate = editOf(playTrack).speed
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

  function positionMs(track: Track, clientX: number): number {
    const rect = bars[track]!.getBoundingClientRect()
    return Math.round(Math.max(0, Math.min(1, (clientX - rect.left) / rect.width)) * duration)
  }

  function editable(track: Track): boolean {
    return track === 'video' || !hasVideo || !linked
  }

  function beginDrag(event: PointerEvent, track: Track, edge: 'start' | 'end'): void {
    if (event.button !== 0 || !editable(track)) return
    event.preventDefault()
    root.focus()
    active = track
    draft = { track, ...span(track) }
    const button = event.currentTarget as HTMLButtonElement
    button.setPointerCapture(event.pointerId)
    drag = { track, edge, pointerId: event.pointerId, button }
  }

  function moveDrag(event: PointerEvent): void {
    if (!drag || !draft || drag.pointerId !== event.pointerId) return
    const point = positionMs(drag.track, event.clientX)
    if (drag.edge === 'start') draft = { ...draft, start: Math.min(point, draft.end - 1) }
    else draft = { ...draft, end: Math.max(point, draft.start + 1) }
    seek(drag.edge === 'start' ? draft.start : draft.end)
  }

  function endDrag(event: PointerEvent): void {
    if (!drag || !draft || drag.pointerId !== event.pointerId) return
    const { button, pointerId, track } = drag
    const { start, end } = draft
    drag = null
    draft = null
    if (button.hasPointerCapture(pointerId)) button.releasePointerCapture(pointerId)
    commit(track, { startMs: start === 0 ? null : start, endMs: end === duration ? null : end })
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

  function chooseSpeed(track: Track, value: string): void {
    custom[track] = value === 'custom'
    if (!custom[track]) commit(track, { speed: Number(value) })
  }

  function commitCustomSpeed(track: Track, input: HTMLInputElement): void {
    const value = evalNumber(input.value)
    if (Number.isFinite(value)) commit(track, { speed: Math.max(0.25, Math.min(4, value)) })
    input.value = String(editOf(track).speed)
  }

  function length(track: Track): number {
    const { start, end } = span(track)
    return (end - start) / editOf(track).speed
  }
</script>

{#snippet speedPicker(track: Track)}
  {@const speed = editOf(track).speed}
  {@const shown = custom[track] || !speeds.includes(speed) ? 'custom' : String(speed)}
  <select class="field" aria-label={t('timeline.speed')} value={shown} onchange={(e) => chooseSpeed(track, e.currentTarget.value)}>
    {#each speeds as choice (choice)}
      <option value={String(choice)}>{t('timeline.speedValue', { speed: choice })}</option>
    {/each}
    <option value="custom">{t('timeline.customSpeed')}</option>
  </select>
  {#if shown === 'custom'}
    <input class="field custom" type="text" inputmode="decimal" use:numeric min="0.25" max="4" step="0.05" value={speed} aria-label={t('timeline.customSpeed')} onchange={(e) => commitCustomSpeed(track, e.currentTarget)} />
  {/if}
{/snippet}

<!-- Keyboard: Space play/pause, I/O set start/end of the active track. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div class="timeline" role="group" aria-label={t('timeline.label')} tabindex="0" bind:this={root} onkeydown={onKeydown}>
  <div class="controls">
    <button class="btn" onclick={() => (playing = !playing)}>{playing ? t('timeline.pause') : t('timeline.play')}</button>
    <span>{t('timeline.position', { current: time(currentMs), duration: time(duration) })}</span>
  </div>
  <div class="tracks">
    {#each rows as track (track)}
      {@const on = track === 'video' ? videoOn : audioOn}
      {@const { start, end } = span(track)}
      <label class="check name" title={t(`timeline.${track}OnTip`)}>
        <input type="checkbox" checked={on} onchange={(e) => onToggle(track, e.currentTarget.checked)} />
        {t(`timeline.${track}Track`)}
      </label>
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
          if (event.target === bars[track] || (event.target as Element).classList.contains('thumb')) seek(positionMs(track, event.clientX))
        }}
      >
        {#if track === 'video' && strip.length > 0}
          <div class="strip">
            {#each strip as src, i (i)}
              {#if src}<img class="thumb" src={fileUrl(src)} alt="" draggable="false" />{:else}<span class="thumb"></span>{/if}
            {/each}
          </div>
        {/if}
        <div class="shade" style:left="0" style:width="{(start / duration) * 100}%"></div>
        <div class="shade" style:left="{(end / duration) * 100}%" style:right="0"></div>
        <div class="selection" style:left="{(start / duration) * 100}%" style:width="{((end - start) / duration) * 100}%"></div>
        <div class="playhead" style:left="{(currentMs / duration) * 100}%"></div>
        {#if editable(track)}
          {#each ['start', 'end'] as const as edge (edge)}
            <button
              class="handle"
              style:left="{((edge === 'start' ? start : end) / duration) * 100}%"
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
        <span class="len muted">{time(length(track))}</span>
      </div>
    {/each}
  </div>
  <div class="bounds muted">{t('timeline.mediaHint')}</div>
</div>

<style>
  .timeline { display: grid; gap: var(--grid-gap); padding: var(--grid-gap); border-top: 1px solid var(--border-1); }
  .timeline:focus-visible { outline: 1px solid var(--accent); outline-offset: -1px; }
  .controls { display: flex; align-items: center; flex-wrap: wrap; gap: var(--grid-gap); font-size: var(--fs-sm); }
  .tracks { display: grid; grid-template-columns: auto 1fr auto; align-items: center; gap: var(--grid-gap); }
  .name, .bounds, .side { font-size: var(--fs-sm); }
  .check { display: inline-flex; align-items: center; gap: 4px; }
  .side { display: flex; align-items: center; gap: var(--grid-gap); }
  .custom { width: 5em; }
  .len { min-width: 4.5em; text-align: end; }
  .track { position: relative; height: 36px; overflow: hidden; background: var(--surface-2); border: 1px solid var(--border-1); border-radius: var(--r-xs); cursor: pointer; }
  .track.active { border-color: var(--accent); }
  .track.off { opacity: 0.35; }
  .strip { position: absolute; inset: 0; display: flex; pointer-events: none; }
  .thumb { flex: 1; min-width: 0; height: 100%; object-fit: cover; }
  .shade { position: absolute; inset-block: 0; background: var(--scrim-1); pointer-events: none; }
  .selection { position: absolute; inset-block: 0; box-sizing: border-box; border: 2px solid var(--accent); border-radius: var(--r-xs); pointer-events: none; }
  .track.locked .selection { border-style: dashed; }
  .playhead { position: absolute; inset-block: 0; width: 2px; background: var(--text-1); pointer-events: none; }
  .handle { position: absolute; top: 0; height: 100%; width: 10px; transform: translateX(-50%); padding: 0; border: 0; border-radius: var(--r-xs); background: var(--accent); cursor: ew-resize; touch-action: none; }
</style>

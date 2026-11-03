<script lang="ts">
  import { onMount } from 'svelte'

  import Dropdown from './Dropdown.svelte'

  import { t } from '../i18n/index.svelte'
  import { isEditable, shortcutKey } from '../keys'
  import { evalNumber, numeric } from '../numeric'
  import type { AnimationInfo } from '../types'

  let {
    info,
    startMs,
    endMs,
    speed,
    onTrim,
    onSpeed,
  }: {
    info: AnimationInfo
    startMs: number | null
    endMs: number | null
    speed: number
    onTrim: (startMs: number | null, endMs: number | null) => void
    onSpeed: (speed: number) => void
  } = $props()

  const speeds = [0.25, 0.5, 1, 2, 4]
  let root: HTMLDivElement
  let track: HTMLDivElement
  let currentMs = $state(0)
  let playing = $state(false)
  let customSelected = $state(false)
  let drag: { edge: 'start' | 'end'; pointerId: number; button: HTMLButtonElement } | null = null
  let draftStart = $state(0)
  let draftEnd = $state(0)

  const duration = $derived(Math.max(1, info.durationMs))
  const start = $derived(drag ? draftStart : (startMs ?? 0))
  const end = $derived(drag ? draftEnd : (endMs ?? duration))
  const selectedSpeed = $derived(customSelected || !speeds.includes(speed) ? 'custom' : String(speed))
  const frameIndex = $derived.by(() => {
    let elapsed = 0
    for (const [i, delay] of info.delaysMs.entries()) {
      elapsed += delay
      if (currentMs < elapsed) return i + 1
    }
    return info.frameCount
  })

  onMount(() => {
    let frame = 0
    let previous = performance.now()
    const tick = (now: number) => {
      if (playing) {
        currentMs += (now - previous) * speed
        if (currentMs >= end) currentMs = start
      }
      previous = now
      frame = requestAnimationFrame(tick)
    }
    frame = requestAnimationFrame(tick)
    return () => cancelAnimationFrame(frame)
  })

  function time(ms: number): string {
    const seconds = Math.max(0, ms) / 1000
    return `${Math.floor(seconds / 60).toString().padStart(2, '0')}:${(seconds % 60).toFixed(1).padStart(4, '0')}`
  }

  function positionMs(clientX: number): number {
    const rect = track.getBoundingClientRect()
    return Math.round(Math.max(0, Math.min(1, (clientX - rect.left) / rect.width)) * duration)
  }

  function beginDrag(event: PointerEvent, edge: 'start' | 'end'): void {
    if (event.button !== 0) return
    event.preventDefault()
    root.focus()
    draftStart = startMs ?? 0
    draftEnd = endMs ?? duration
    const button = event.currentTarget as HTMLButtonElement
    button.setPointerCapture(event.pointerId)
    drag = { edge, pointerId: event.pointerId, button }
  }

  function moveDrag(event: PointerEvent): void {
    if (!drag || drag.pointerId !== event.pointerId) return
    const point = positionMs(event.clientX)
    if (drag.edge === 'start') draftStart = Math.min(point, draftEnd - 1)
    else draftEnd = Math.max(point, draftStart + 1)
  }

  function endDrag(event: PointerEvent): void {
    if (!drag || drag.pointerId !== event.pointerId) return
    const { button, pointerId } = drag
    drag = null
    if (button.hasPointerCapture(pointerId)) button.releasePointerCapture(pointerId)
    onTrim(draftStart === 0 ? null : draftStart, draftEnd === duration ? null : draftEnd)
  }

  function onKeydown(event: KeyboardEvent): void {
    if (isEditable(event.target)) return
    const key = shortcutKey(event)
    if (event.code === 'Space') {
      playing = !playing
    } else if (key === 'i') {
      onTrim(Math.min(Math.round(currentMs), end - 1), endMs)
    } else if (key === 'o') {
      onTrim(startMs, Math.max(Math.round(currentMs), start + 1))
    } else {
      return
    }
    event.preventDefault()
    event.stopPropagation()
  }

  function chooseSpeed(value: string): void {
    customSelected = value === 'custom'
    if (!customSelected) onSpeed(Number(value))
  }

  function commitCustomSpeed(event: Event): void {
    const input = event.currentTarget as HTMLInputElement
    const value = evalNumber(input.value)
    if (Number.isFinite(value)) onSpeed(Math.max(0.25, Math.min(4, value)))
    input.value = String(speed)
  }
</script>

<!-- Keyboard: Space play/pause, I/O set start/end (docs/tools/crop-stretch.md). -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div class="timeline" role="group" aria-label={t('timeline.label')} tabindex="0" bind:this={root} onkeydown={onKeydown}>
  <div class="controls">
    <button class="btn" onclick={() => (playing = !playing)}>{playing ? t('timeline.pause') : t('timeline.play')}</button>
    <span>{t('timeline.position', { current: time(currentMs), duration: time(duration) })}</span>
    <span>{t('timeline.frame', { current: frameIndex, total: info.frameCount })}</span>
    <label class="speed">
      <span>{t('timeline.speed')}</span>
      <Dropdown
        label={t('timeline.speed')}
        value={selectedSpeed}
        options={[
          ...speeds.map((s) => ({ value: String(s), label: t('timeline.speedValue', { speed: s }) })),
          { value: 'custom', label: t('timeline.customSpeed') },
        ]}
        onChange={chooseSpeed}
      />
    </label>
    {#if selectedSpeed === 'custom'}
      <input class="field custom" type="text" inputmode="decimal" use:numeric min="0.25" max="4" step="0.05" value={speed} aria-label={t('timeline.customSpeed')} onchange={commitCustomSpeed} />
    {/if}
  </div>
  <div class="tracks">
    <span class="track-label">{t('timeline.visualTrack')}</span>
    <!-- Click to seek; keyboard users seek with playback and I/O. -->
    <!-- svelte-ignore a11y_click_events_have_key_events -->
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="track" bind:this={track} onclick={(event) => {
      if (event.target === track) currentMs = positionMs(event.clientX)
    }}>
      <div class="selection" style:left="{(start / duration) * 100}%" style:width="{((end - start) / duration) * 100}%"></div>
      <div class="playhead" style:left="{(currentMs / duration) * 100}%"></div>
      <button
        class="handle start"
        style:left="{(start / duration) * 100}%"
        aria-label={t('timeline.startHandle')}
        onpointerdown={(event) => beginDrag(event, 'start')}
        onpointermove={moveDrag}
        onpointerup={endDrag}
        onpointercancel={endDrag}
        onlostpointercapture={endDrag}
      ></button>
      <button
        class="handle end"
        style:left="{(end / duration) * 100}%"
        aria-label={t('timeline.endHandle')}
        onpointerdown={(event) => beginDrag(event, 'end')}
        onpointermove={moveDrag}
        onpointerup={endDrag}
        onpointercancel={endDrag}
        onlostpointercapture={endDrag}
      ></button>
    </div>
  </div>
  <div class="bounds">{t('timeline.range', { start: time(start), end: time(end) })}</div>
</div>

<style>
  .timeline { --text-1: var(--ink-plate); --text-2: #3b3834; --text-3: var(--steel-1); display: grid; gap: var(--grid-gap); padding: var(--grid-gap); color: var(--ink-plate); background: var(--tx-plate) 0 0 / 256px 256px var(--steel-3); border-top: var(--beam) solid transparent; border-image: var(--tx-beam-h) 10 0 0 0 / var(--beam) 0 0 0 repeat; }
  .timeline:focus-visible { outline: 1px solid var(--accent); outline-offset: -1px; }
  .controls { display: flex; align-items: center; flex-wrap: wrap; gap: var(--grid-gap); font-size: var(--fs-sm); }
  .speed { display: inline-flex; align-items: center; gap: var(--grid-gap); margin-left: auto; }
  .custom { width: 6em; }
  .tracks { display: grid; grid-template-columns: auto 1fr; align-items: center; gap: var(--grid-gap); }
  .track-label, .bounds { font-size: var(--fs-sm); }
  .track { position: relative; height: 24px; background: var(--tx-well) 0 0 / 128px 128px var(--well-0); border: 0; box-shadow: var(--sunken); }
  .selection { position: absolute; inset-block: 0; background: var(--accent-soft); pointer-events: none; }
  .playhead { position: absolute; inset-block: 0; width: 1px; background: var(--accent); pointer-events: none; }
  .handle { position: absolute; top: 0; height: 100%; width: var(--grid-gap); transform: translateX(-50%); padding: 0; border: 0; background: var(--hazard); box-shadow: inset 1px 1px 0 #fff0a8, inset -1px -1px 0 #9a7810, 0 0 0 1px var(--hazard-ink); cursor: ew-resize; touch-action: none; }
</style>

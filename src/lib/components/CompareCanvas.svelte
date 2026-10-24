<!--
  Zoomable before/after comparison (idea 8): ImageCanvas with the "after"
  image laid over "before" and clipped at the divider. The divider lives in
  screen space, so it stays put while the view zooms (wheel) and pans
  (drag, middle button); only its grip is draggable, the rest of the area
  belongs to the canvas. Both images must have the same size (Compress).
  Without `after` it is just the zoomable image, so the view keeps its zoom
  when a result arrives.
-->
<script lang="ts">
  import { t } from '../i18n/index.svelte'
  import { fileUrl } from '../ipc'
  import ImageCanvas from './ImageCanvas.svelte'

  let {
    before,
    after,
    width,
    height,
  }: {
    before: string
    /** null: nothing to compare yet, just the zoomable "before". */
    after: string | null
    width: number
    height: number
  } = $props()

  let wrap: HTMLDivElement
  let viewWidth = $state(0)
  let position = $state(50)
  let scale = $state(1)
  let offsetX = $state(0)
  let offsetY = $state(0)
  let dragging: number | null = null

  // Zoomed in, show real pixels: smoothing would hide compression artifacts.
  const pixelated = $derived(scale >= 2)

  // Divider in image pixels: everything left of it shows "before".
  const clip = $derived(Math.max(0, Math.min(width, ((position / 100) * viewWidth - offsetX) / scale)))

  function moveTo(clientX: number): void {
    const rect = wrap.getBoundingClientRect()
    position = Math.max(0, Math.min(100, ((clientX - rect.left) / rect.width) * 100))
  }

  function grab(e: PointerEvent): void {
    if (e.button !== 0) return
    e.preventDefault()
    e.stopPropagation()
    dragging = e.pointerId
    ;(e.currentTarget as Element).setPointerCapture(e.pointerId)
  }

  function drag(e: PointerEvent): void {
    if (dragging === e.pointerId) moveTo(e.clientX)
  }

  function release(e: PointerEvent): void {
    if (dragging !== e.pointerId) return
    dragging = null
    const el = e.currentTarget as Element
    if (el.hasPointerCapture(e.pointerId)) el.releasePointerCapture(e.pointerId)
  }

  function onKey(e: KeyboardEvent): void {
    const step = e.shiftKey ? 10 : 2
    if (e.key === 'ArrowLeft') position = Math.max(0, position - step)
    else if (e.key === 'ArrowRight') position = Math.min(100, position + step)
    else return
    e.preventDefault()
  }
</script>

<div class="compare" bind:this={wrap} bind:clientWidth={viewWidth}>
  <ImageCanvas path={before} {width} {height} padding={16} leftPans {pixelated} bind:scale bind:offsetX bind:offsetY>
    {#if after}
      <img class="after" class:pixelated src={fileUrl(after)} alt="" draggable="false" style:clip-path="inset(0 0 0 {clip}px)" />
    {/if}
  </ImageCanvas>
  {#if after}
    <div class="divider" style:left="{position}%">
      <span
        class="grip"
        role="slider"
        tabindex="0"
        aria-label={`${t('compare.before')} / ${t('compare.after')}`}
        aria-valuemin="0"
        aria-valuemax="100"
        aria-valuenow={Math.round(position)}
        onpointerdown={grab}
        onpointermove={drag}
        onpointerup={release}
        onpointercancel={release}
        onkeydown={onKey}
      ></span>
    </div>
    <span class="tag start">{t('compare.before')}</span>
    <span class="tag end">{t('compare.after')}</span>
  {/if}
</div>

<style>
  .compare {
    position: relative;
    width: 100%;
    height: 100%;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
    user-select: none;
  }

  .after {
    position: absolute;
    inset: 0;
    display: block;
    width: 100%;
    height: 100%;
    pointer-events: none;
  }

  .after.pixelated {
    image-rendering: pixelated;
  }

  .divider {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 2px;
    margin-left: -1px;
    background: var(--accent);
    box-shadow: 0 0 0 1px var(--scrim-1);
    pointer-events: none;
  }

  /* Wide invisible hit area around the line. */
  .grip {
    position: absolute;
    top: 0;
    bottom: 0;
    left: -8px;
    width: 18px;
    cursor: ew-resize;
    pointer-events: auto;
    outline: none;
  }

  .grip:focus-visible {
    background: var(--accent-soft);
  }

  .tag {
    position: absolute;
    top: 10px;
    padding: 2px 8px;
    border-radius: var(--r-pill);
    font-size: var(--fs-xs);
    color: var(--text-bright);
    background: var(--scrim-2);
    pointer-events: none;
  }

  .tag.start {
    left: 10px;
  }

  .tag.end {
    right: 10px;
  }
</style>

<!--
  Zoomable before/after comparison (idea 8): ImageCanvas with the "after"
  image laid over "before" and clipped at the divider. The divider lives in
  screen space, so it stays put while the view zooms (wheel) and pans
  (drag, middle button); only its grip is draggable, the rest of the area
  belongs to the canvas. Both images must have the same size (Compress).
  Without `after` it is just the zoomable image, so the view keeps its zoom
  when a result arrives.

  Remove background: `afterRect` places a trimmed result inside the source,
  `checker` lays the transparency checkerboard under "after" so the source
  does not show through its transparent parts, and `children` adds a layer
  in image units on top (the brush). With `leftPans` off, a plain left drag
  goes to that layer.
-->
<script lang="ts">
  import type { Snippet } from 'svelte'

  import { t } from '../i18n/index.svelte'
  import { fileUrl } from '../ipc'
  import ImageCanvas from './ImageCanvas.svelte'

  let {
    before,
    after,
    width,
    height,
    afterRect = null,
    checker = false,
    leftPans = true,
    children,
    scale = $bindable(1),
  }: {
    before: string
    /** null: nothing to compare yet, just the zoomable "before". */
    after: string | null
    width: number
    height: number
    /** Where "after" sits in "before" (image pixels); null: it covers it. */
    afterRect?: { x: number; y: number; width: number; height: number } | null
    /** Checkerboard under "after", for results with transparency. */
    checker?: boolean
    leftPans?: boolean
    children?: Snippet
    scale?: number
  } = $props()

  let canvas: ImageCanvas
  let wrap: HTMLDivElement
  let viewWidth = $state(0)
  let position = $state(50)
  let offsetX = $state(0)
  let offsetY = $state(0)
  let dragging: number | null = null

  // Zoomed in, show real pixels: smoothing would hide compression artifacts.
  const pixelated = $derived(scale >= 2)

  // Divider in image pixels: everything left of it shows "before".
  const clip = $derived(Math.max(0, Math.min(width, ((position / 100) * viewWidth - offsetX) / scale)))

  export function clientToImage(clientX: number, clientY: number): { x: number; y: number } {
    return canvas.clientToImage(clientX, clientY)
  }

  export function focus(): void {
    canvas.focus()
  }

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
  <ImageCanvas bind:this={canvas} path={before} {width} {height} padding={16} {leftPans} {pixelated} bind:scale bind:offsetX bind:offsetY>
    {#if after}
      <div class="after-layer" class:checker style:clip-path="inset(0 0 0 {clip}px)">
        <img
          class="after"
          class:pixelated
          src={fileUrl(after)}
          alt=""
          draggable="false"
          style:left="{afterRect?.x ?? 0}px"
          style:top="{afterRect?.y ?? 0}px"
          style:width={afterRect ? `${afterRect.width}px` : '100%'}
          style:height={afterRect ? `${afterRect.height}px` : '100%'}
        />
      </div>
    {/if}
    {@render children?.()}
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

  .after-layer {
    position: absolute;
    inset: 0;
    pointer-events: none;
  }

  /* The same checkerboard as ImageCanvas, so "after" hides the source. */
  .after-layer.checker {
    background-color: var(--surface-2);
    background-image:
      linear-gradient(45deg, var(--overlay-1) 25%, transparent 25%, transparent 75%, var(--overlay-1) 75%),
      linear-gradient(45deg, var(--overlay-1) 25%, transparent 25%, transparent 75%, var(--overlay-1) 75%);
    background-size: 16px 16px;
    background-position: 0 0, 8px 8px;
  }

  .after {
    position: absolute;
    display: block;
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

<!--
  Zoomable before/after comparison (idea 8): ImageCanvas with the "after"
  image laid over "before" and clipped at the divider. The divider lives in
  view space: it starts in the middle and does not follow the camera, the
  picture moves under it while the view zooms (wheel) and pans (drag, middle
  button). Grabbing the line with the left button moves it left or right;
  the hit zone is checked on the whole view in the capture phase, so the
  wheel still zooms over the line. Both images must have the same size (Compress).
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
  let viewWidth = $state(0)
  /** Divider as a fraction of the view width. */
  let position = $state(0.5)
  let near = $state(false)
  let dragging: number | null = $state(null)
  let offsetX = $state(0)
  let offsetY = $state(0)

  // Zoomed in, show real pixels: smoothing would hide compression artifacts.
  const pixelated = $derived(scale >= 2)

  // Screen pixels around the line that grab it.
  const GRAB = 8

  const lineX = $derived(position * viewWidth)
  // Divider in image pixels: everything left of the line shows "before".
  const clip = $derived(Math.max(0, Math.min(width, (lineX - offsetX) / scale)))

  export function clientToImage(clientX: number, clientY: number): { x: number; y: number } {
    return canvas.clientToImage(clientX, clientY)
  }

  export function focus(): void {
    canvas.focus()
  }

  function viewX(e: PointerEvent): number {
    return e.clientX - (e.currentTarget as Element).getBoundingClientRect().left
  }

  function grab(e: PointerEvent): void {
    if (!after || e.button !== 0 || Math.abs(viewX(e) - lineX) > GRAB) return
    // Ahead of the canvas: the press moves the line instead of panning or painting.
    e.preventDefault()
    e.stopPropagation()
    dragging = e.pointerId
    ;(e.currentTarget as Element).setPointerCapture(e.pointerId)
  }

  function move(e: PointerEvent): void {
    if (dragging === e.pointerId) {
      if (viewWidth > 0) position = Math.max(0, Math.min(1, viewX(e) / viewWidth))
      return
    }
    near = !!after && e.buttons === 0 && Math.abs(viewX(e) - lineX) <= GRAB
  }

  function release(e: PointerEvent): void {
    if (dragging !== e.pointerId) return
    dragging = null
    const el = e.currentTarget as Element
    if (el.hasPointerCapture(e.pointerId)) el.releasePointerCapture(e.pointerId)
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="compare"
  class:near={near || dragging !== null}
  bind:clientWidth={viewWidth}
  onpointerdowncapture={grab}
  onpointermovecapture={move}
  onpointerup={release}
  onpointercancel={release}
  onpointerleave={() => (near = false)}
>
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
    <div class="divider" style:left="{position * 100}%"></div>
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

  /* The same checkerboard as ImageCanvas, so "after" hides the source. Most
     themes have a translucent --surface-2, so it sits on the opaque --bg-0
     (as ImageCanvas's does on the viewport); otherwise the source shows
     through the transparent parts of the result. */
  .after-layer.checker {
    background-color: var(--bg-0);
    background-image:
      linear-gradient(45deg, var(--overlay-1) 25%, transparent 25%, transparent 75%, var(--overlay-1) 75%),
      linear-gradient(45deg, var(--overlay-1) 25%, transparent 25%, transparent 75%, var(--overlay-1) 75%),
      linear-gradient(var(--surface-2), var(--surface-2));
    background-size: 16px 16px;
    background-position: 0 0, 8px 8px, 0 0;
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

  /* Over the line the whole view shows the resize cursor, above the canvas's own. */
  .compare.near,
  .compare.near :global(*) {
    cursor: ew-resize !important;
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

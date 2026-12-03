<script lang="ts">
  import { onMount, type Snippet } from 'svelte'

  import { t } from '../i18n/index.svelte'
  import { fileUrl } from '../ipc'
  import { pinch } from '../pinch'

  export interface CanvasPoint { x: number; y: number }

  let {
    path,
    width,
    height,
    children,
    onCanvasKeydown,
    scale = $bindable(1),
    padding = 0,
    fitKey,
    pixelated = false,
    leftPans = false,
    offsetX = $bindable(0),
    offsetY = $bindable(0),
  }: {
    path: string
    /** Content size in canvas units; the image is stretched to fill it. */
    width: number
    height: number
    children?: Snippet
    onCanvasKeydown?: (event: KeyboardEvent) => void
    /** Screen pixels per canvas unit; bind it to keep overlays a constant size. */
    scale?: number
    /** Screen pixels kept free around the image on fit, e.g. for crop handles. */
    padding?: number
    /** The view refits when this changes. Default: path and size. */
    fitKey?: string
    /** Show pixels as hard squares (Nearest filter, pixel art). */
    pixelated?: boolean
    /** A plain left drag pans (views with nothing else to drag). */
    leftPans?: boolean
    /** Screen position of the content's top-left corner in the viewport. */
    offsetX?: number
    offsetY?: number
  } = $props()

  let viewport: HTMLDivElement
  let spaceHeld = false
  let pan: { pointerId: number; x: number; y: number; offsetX: number; offsetY: number } | null = null
  let fittedKey = ''
  let tween = 0

  export function clientToImage(clientX: number, clientY: number): CanvasPoint {
    const rect = viewport.getBoundingClientRect()
    return { x: (clientX - rect.left - offsetX) / scale, y: (clientY - rect.top - offsetY) / scale }
  }

  export function imageToClient(x: number, y: number): CanvasPoint {
    const rect = viewport.getBoundingClientRect()
    return { x: rect.left + offsetX + x * scale, y: rect.top + offsetY + y * scale }
  }

  export function focus(): void {
    viewport.focus()
  }

  export function viewportRect(): DOMRect {
    return viewport.getBoundingClientRect()
  }

  /** Moves the view so canvas point (x, y) sits under client point (clientX, clientY). */
  export function pin(x: number, y: number, clientX: number, clientY: number): void {
    stopTween()
    const rect = viewport.getBoundingClientRect()
    offsetX = clientX - rect.left - x * scale
    offsetY = clientY - rect.top - y * scale
  }

  /** Centers the whole content in the view; `animate` glides there. */
  export function fit(animate = false): void {
    if (!viewport || width <= 0 || height <= 0) return
    const room = (size: number) => Math.max(1, size - 2 * padding)
    const nextScale = Math.min(room(viewport.clientWidth) / width, room(viewport.clientHeight) / height)
    const target = {
      scale: nextScale,
      x: (viewport.clientWidth - width * nextScale) / 2,
      y: (viewport.clientHeight - height * nextScale) / 2,
    }
    stopTween()
    if (!animate || matchMedia('(prefers-reduced-motion: reduce)').matches) {
      scale = target.scale
      offsetX = target.x
      offsetY = target.y
      return
    }
    const from = { scale, x: offsetX, y: offsetY }
    const started = performance.now()
    const step = (now: number) => {
      const p = Math.min(1, (now - started) / 240)
      const k = 1 - (1 - p) ** 3
      scale = from.scale + (target.scale - from.scale) * k
      offsetX = from.x + (target.x - from.x) * k
      offsetY = from.y + (target.y - from.y) * k
      tween = p < 1 ? requestAnimationFrame(step) : 0
    }
    tween = requestAnimationFrame(step)
  }

  function stopTween(): void {
    if (tween) cancelAnimationFrame(tween)
    tween = 0
  }

  export function actualSize(): void {
    if (!viewport) return
    stopTween()
    scale = 1
    offsetX = (viewport.clientWidth - width) / 2
    offsetY = (viewport.clientHeight - height) / 2
  }

  $effect(() => {
    const key = fitKey ?? `${path}\u0000${width}\u0000${height}`
    if (key !== fittedKey && viewport) {
      fittedKey = key
      fit()
    }
  })

  onMount(() => {
    const observer = new ResizeObserver(() => fit())
    observer.observe(viewport)
    return () => {
      observer.disconnect()
      stopTween()
    }
  })

  // Plain wheel zooms around the cursor; there is nothing to scroll here.
  function zoomBy(factor: number, clientX: number, clientY: number): void {
    stopTween()
    const point = clientToImage(clientX, clientY)
    const rect = viewport.getBoundingClientRect()
    scale = Math.max(0.05, Math.min(16, scale * factor))
    offsetX = clientX - rect.left - point.x * scale
    offsetY = clientY - rect.top - point.y * scale
    // Zooming mid-pan (wheel turned while held): continue the pan from here.
    if (pan) pan = { ...pan, x: clientX, y: clientY, offsetX, offsetY }
  }

  function onWheel(event: WheelEvent): void {
    event.preventDefault()
    zoomBy(Math.exp(-event.deltaY * 0.002), event.clientX, event.clientY)
  }

  // The middle button would start Chromium's autoscroll, which swallows the
  // wheel until the button is released.
  function onMouseDown(event: MouseEvent): void {
    if (event.button === 1) event.preventDefault()
  }

  function onPointerDown(event: PointerEvent): void {
    viewport.focus()
    if (event.button !== 1 && !((spaceHeld || leftPans) && event.button === 0)) return
    event.preventDefault()
    event.stopPropagation()
    stopTween()
    pan = { pointerId: event.pointerId, x: event.clientX, y: event.clientY, offsetX, offsetY }
    viewport.setPointerCapture(event.pointerId)
  }

  function onPointerMove(event: PointerEvent): void {
    if (!pan || event.pointerId !== pan.pointerId) return
    offsetX = pan.offsetX + event.clientX - pan.x
    offsetY = pan.offsetY + event.clientY - pan.y
  }

  function endPan(event: PointerEvent): void {
    if (!pan || event.pointerId !== pan.pointerId) return
    pan = null
    if (viewport.hasPointerCapture(event.pointerId)) viewport.releasePointerCapture(event.pointerId)
  }

  function onKeyDown(event: KeyboardEvent): void {
    if ((event.ctrlKey || event.metaKey) && event.key === '0') {
      fit()
      event.preventDefault()
      event.stopPropagation()
      return
    }
    if ((event.ctrlKey || event.metaKey) && event.key === '1') {
      actualSize()
      event.preventDefault()
      event.stopPropagation()
      return
    }
    if (event.code === 'Space' && !event.repeat) {
      spaceHeld = true
      event.preventDefault()
    }
    onCanvasKeydown?.(event)
  }

  function onKeyUp(event: KeyboardEvent): void {
    if (event.code === 'Space') spaceHeld = false
  }
</script>

<!-- Focusable so canvas-only shortcuts (A, arrows, Ctrl+0/1) work. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div
  class="viewport"
  class:grab={leftPans}
  role="application"
  aria-label={t('canvas.label')}
  tabindex="0"
  bind:this={viewport}
  onwheel={onWheel}
  use:pinch={zoomBy}
  onpointerdowncapture={onPointerDown}
  onmousedown={onMouseDown}
  onpointermove={onPointerMove}
  onpointerup={endPan}
  onpointercancel={endPan}
  onkeydown={onKeyDown}
  onkeyup={onKeyUp}
  onblur={() => (spaceHeld = false)}
>
  <div
    class="image-layer"
    style:width="{width}px"
    style:height="{height}px"
    style:transform="translate({offsetX}px, {offsetY}px) scale({scale})"
  >
    <img src={fileUrl(path)} alt="" draggable="false" class:pixelated />
    {@render children?.()}
  </div>
</div>

<style>
  .viewport {
    position: relative;
    width: 100%;
    height: 100%;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
    background: transparent;
    touch-action: none;
    outline: none;
  }

  .viewport.grab {
    cursor: grab;
  }

  .viewport.grab:active {
    cursor: grabbing;
  }

  .viewport:focus-visible {
    outline: 1px solid var(--accent);
    outline-offset: -1px;
  }

  .image-layer {
    position: absolute;
    top: 0;
    left: 0;
    transform-origin: top left;
    background-color: var(--surface-2);
    background-image:
      linear-gradient(45deg, var(--overlay-1) 25%, transparent 25%, transparent 75%, var(--overlay-1) 75%),
      linear-gradient(45deg, var(--overlay-1) 25%, transparent 25%, transparent 75%, var(--overlay-1) 75%);
    background-size: 16px 16px;
    background-position: 0 0, 8px 8px;
  }

  img {
    display: block;
    width: 100%;
    height: 100%;
    pointer-events: none;
    user-select: none;
  }

  img.pixelated {
    image-rendering: pixelated;
  }
</style>

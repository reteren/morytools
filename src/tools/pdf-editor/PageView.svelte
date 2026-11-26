<!--
  One page, large, with what Edit / Sign / Crop add on top of it.
  Canvas units are PDF points of the page as shown (top-left origin), the
  same space the marks and crop are sent to Rust in.
-->
<script lang="ts">
  import ImageCanvas from '../../lib/components/ImageCanvas.svelte'
  import * as ipc from '../../lib/ipc'
  import type { PdfMark, PdfPage } from '../../lib/types'
  import { corners, distanceToBox, drag, handlePoints, type Handle, type TransformState } from '../editor/core/transform'
  import { bounds, css, distanceTo, fontFamily, frameOf, moved, toBox, transformed, type PageTool } from './pdf'

  let {
    image,
    page,
    index,
    tool,
    marks,
    crop = $bindable(),
    selectedMark = $bindable(),
    newMark,
    lineWidth,
    place,
    onAddMark,
    onChangeMark,
  }: {
    /** The page rendered as a picture. */
    image: string
    page: PdfPage
    /** 0-based page index the marks refer to. */
    index: number
    tool: PageTool
    marks: PdfMark[]
    /** Crop frame as shares of the page: left, top, right, bottom. */
    crop: [number, number, number, number] | null
    /** Index into `marks` (all pages). */
    selectedMark: number | null
    /** A shape with the panel's style, spanning the dragged box. */
    newMark: (kind: 'text' | 'rect' | 'ellipse' | 'line' | 'ink', a: [number, number], b: [number, number]) => PdfMark
    /** The tools' line width: the ring round the pointer of Draw and Line. */
    lineWidth: number
    /** What a click places (picture, signature), centred on the point. */
    place: ((x: number, y: number) => PdfMark | null) | null
    onAddMark: (mark: PdfMark) => void
    onChangeMark: (i: number, mark: PdfMark) => void
  } = $props()

  let canvas = $state<ImageCanvas>()
  let area = $state<HTMLDivElement>()
  let scale = $state(1)
  type Gesture =
    | { kind: 'box'; pointerId: number; a: [number, number]; b: [number, number] }
    | { kind: 'ink'; pointerId: number; points: [number, number][] }
    /** `cycle`: a click without a drag steps to the next object under the pointer. */
    | { kind: 'move'; pointerId: number; mark: number; from: [number, number]; original: PdfMark; dx: number; dy: number; cycle: boolean }
    /** A handle or the turning zone of the chosen object's frame (as Ctrl+T in Photoshop). */
    | { kind: 'xform'; pointerId: number; mark: number; handle: Handle; start: TransformState; from: Point; to: Point; shift: boolean; alt: boolean; original: PdfMark }
  type Point = { x: number; y: number }
  let gesture = $state<Gesture | null>(null)
  /** Gap between a mark and its selection frame, in points. */
  const FRAME = 3

  const onPage = $derived(marks.map((m, i) => ({ m, i })).filter(({ m }) => m.page === index))

  function point(e: PointerEvent): [number, number] {
    const p = canvas!.clientToImage(e.clientX, e.clientY)
    return [Math.max(0, Math.min(page.width, p.x)), Math.max(0, Math.min(page.height, p.y))]
  }

  /** Not held to the page: a frame is turned and scaled from outside it too. */
  function rawPoint(e: PointerEvent): Point {
    return canvas!.clientToImage(e.clientX, e.clientY)
  }

  // ---- the chosen object's frame: scale by its handles, turn just outside its corners --

  /** Handle size and reach, and how far outside a corner the turning zone goes, in screen pixels. */
  const HANDLE_PX = 4
  const HANDLE_REACH_PX = 7
  const TURN_PX = 24
  const CORNERS: Handle[] = ['nw', 'ne', 'se', 'sw']

  /**
   * The handles a frame offers: text only scales evenly (corners); a side
   * too short on screen to hold three handles loses those along it, so a
   * thin line is still easy to grab and move.
   */
  function handlesOf(m: PdfMark, st: TransformState): Handle[] {
    const [nw, ne, , sw] = corners(st)
    const across = Math.hypot(ne.x - nw.x, ne.y - nw.y) * scale
    const down = Math.hypot(sw.x - nw.x, sw.y - nw.y) * scale
    const r = HANDLE_REACH_PX * 2
    const wide = across >= r
    const tall = down >= r
    const out: Handle[] = wide && tall ? [...CORNERS] : []
    if (m.kind === 'text') return out
    // A side's middle handle needs room between the corners; a thin line keeps the pair along it.
    if (across >= r * 2) out.push(...(tall ? (['n', 's'] as Handle[]) : (['e', 'w'] as Handle[])))
    if (down >= r * 2) out.push(...(wide ? (['e', 'w'] as Handle[]) : (['n', 's'] as Handle[])))
    return [...new Set(out)]
  }

  /** The chosen mark, if it is on this page. */
  function chosen(): PdfMark | null {
    if (selectedMark === null) return null
    const m = marks[selectedMark]
    return m && m.page === index ? m : null
  }

  /** What a press at `p` does to the chosen object's frame: a handle, 'rotate', 'move' inside, or nothing. */
  function frameAt(p: Point): Handle | null {
    const m = chosen()
    if (!m) return null
    const st = frameOf(m, FRAME)
    const at = handlePoints(st, scale)
    let best: Handle | null = null
    let reach = HANDLE_REACH_PX / scale
    for (const h of handlesOf(m, st)) {
      const d = Math.hypot(p.x - at[h].x, p.y - at[h].y)
      if (d <= reach) {
        reach = d
        best = h
      }
    }
    if (best) return best
    if (distanceToBox(st, p) === 0) return 'move'
    const near = Math.min(...corners(st).map((c) => Math.hypot(p.x - c.x, p.y - c.y)))
    return near * scale <= TURN_PX ? 'rotate' : null
  }

  /** The frame as the gesture leaves it. */
  function dragged(g: Extract<Gesture, { kind: 'xform' }>): TransformState {
    // Text scales evenly, whatever Shift says.
    return drag(g.start, g.handle, g.from, g.to, { shift: g.shift && (g.handle === 'rotate' || g.original.kind !== 'text'), alt: g.alt })
  }
  function boxOf(a: [number, number], b: [number, number]) {
    return { x: Math.min(a[0], b[0]), y: Math.min(a[1], b[1]), width: Math.abs(b[0] - a[0]), height: Math.abs(b[1] - a[1]) }
  }

  /** How far from an object a press still takes it, in screen pixels. */
  const REACH = 8

  /** Marks of this page under `p`, nearest first (the topmost on a tie). */
  function under(p: [number, number]): number[] {
    const reach = REACH / scale
    // Inside a closed shape counts too, behind anything nearer.
    const inside = (m: PdfMark) => (m.kind === 'rect' || m.kind === 'ellipse') && toBox(m, p) === 0
    return onPage
      .map(({ m, i }) => ({ i, d: distanceTo(m, p), m }))
      .filter(({ d, m }) => d <= reach || inside(m))
      .sort((x, y) => x.d - y.d || y.i - x.i)
      .map(({ i }) => i)
  }

  /** The press is inside the selection frame of the chosen mark: it moves it. */
  function inSelected(p: [number, number]): boolean {
    if (selectedMark === null) return false
    const m = marks[selectedMark]
    return !!m && m.page === index && toBox(m, p, FRAME + REACH / scale) === 0
  }

  function startXform(e: PointerEvent, handle: Handle): void {
    const original = marks[selectedMark!]!
    ;(e.target as Element).setPointerCapture(e.pointerId)
    const from = rawPoint(e)
    gesture = { kind: 'xform', pointerId: e.pointerId, mark: selectedMark!, handle, start: frameOf(original), from, to: from, shift: e.shiftKey, alt: e.altKey, original }
    turnAt = handle === 'rotate' ? from : null
    e.stopPropagation()
  }

  /** A press beside the page: a frame near the page's edge has handles and its turning zone out there. */
  function downAround(e: PointerEvent): void {
    if (e.button !== 0 || !(e.target instanceof Element) || e.target.closest('.overlay')) return
    const handle = frameAt(rawPoint(e))
    if (handle && handle !== 'move') startXform(e, handle)
  }

  function down(e: PointerEvent): void {
    // Middle button and Space-drag pan the canvas.
    if (e.button !== 0) return
    const p = point(e)
    const target = e.currentTarget as SVGSVGElement
    // The chosen object moves from anywhere inside its frame, with any tool.
    const grab = (i: number, cycle: boolean) => {
      target.setPointerCapture(e.pointerId)
      gesture = { kind: 'move', pointerId: e.pointerId, mark: i, from: p, original: marks[i]!, dx: 0, dy: 0, cycle }
      e.stopPropagation()
    }
    const handle = frameAt(rawPoint(e))
    if (handle && handle !== 'move') return startXform(e, handle)
    if (inSelected(p)) return grab(selectedMark!, tool === 'select')
    if (tool === 'select') {
      const hits = under(p)
      if (hits.length === 0) {
        selectedMark = null
        return
      }
      selectedMark = hits[0]!
      return grab(hits[0]!, false)
    }
    if (tool === 'place') {
      const m = place?.(p[0], p[1])
      if (m) onAddMark({ ...m, page: index })
      return
    }
    // Text goes in on release: the click's mousedown would otherwise focus
    // the canvas after the text field took the focus.
    if (tool === 'text') e.preventDefault()
    selectedMark = null
    target.setPointerCapture(e.pointerId)
    gesture = tool === 'ink' ? { kind: 'ink', pointerId: e.pointerId, points: [p] } : { kind: 'box', pointerId: e.pointerId, a: p, b: p }
    e.stopPropagation()
  }

  function moveGesture(e: PointerEvent): void {
    if (!gesture) {
      hover(e)
      return
    }
    if (e.pointerId !== gesture.pointerId) return
    const p = point(e)
    pointer = p
    if (gesture.kind === 'xform') {
      gesture.to = rawPoint(e)
      gesture.shift = e.shiftKey
      gesture.alt = e.altKey
      turnAt = gesture.to
      return
    }
    if (gesture.kind === 'box') gesture.b = p
    else if (gesture.kind === 'ink') gesture.points.push(p)
    else {
      gesture.dx = p[0] - gesture.from[0]
      gesture.dy = p[1] - gesture.from[1]
    }
  }

  /** The move cursor wherever a press would move something. */
  let movable = $state(false)
  /** The pointer over the page (page points), for the brush ring. */
  let pointer = $state<[number, number] | null>(null)
  /** The frame handle under the pointer: its resize or turn cursor. */
  let overHandle = $state<Handle | null>(null)
  /** Where the turn cursor is drawn (not held to the page). */
  let turnAt = $state<Point | null>(null)
  function hover(e: PointerEvent): void {
    const target = e.target instanceof Element ? e.target : null
    if (!canvas || !target || !area?.contains(target)) {
      movable = false
      pointer = null
      overHandle = null
      turnAt = null
      return
    }
    // The frame's handles and turning zone reach past the page; drawing does not.
    const h = frameAt(rawPoint(e))
    overHandle = h && h !== 'move' ? h : null
    turnAt = overHandle === 'rotate' ? rawPoint(e) : null
    const sheet = !!target.closest('.overlay')
    const p = point(e)
    pointer = sheet ? p : null
    movable = sheet && !overHandle && (inSelected(p) || (tool === 'select' && under(p).length > 0))
  }

  /** The handle being dragged, or under the pointer. */
  const activeHandle = $derived(gesture?.kind === 'xform' ? gesture.handle : gesture ? null : overHandle)

  /** A resize cursor along the handle's direction as the frame is turned now. */
  const handleCursor = $derived.by(() => {
    if (!activeHandle || activeHandle === 'move') return null
    if (activeHandle === 'rotate') return 'none'
    const st = frame?.state
    if (!st) return null
    const at = handlePoints(st, scale)
    const a = Math.atan2(at[activeHandle].y - at.move.y, at[activeHandle].x - at.move.x)
    const step = (((Math.round(a / (Math.PI / 4)) % 4) + 4) % 4) as 0 | 1 | 2 | 3
    return ['ew-resize', 'nwse-resize', 'ns-resize', 'nesw-resize'][step]
  })

  /**
   * Draw and Line show the line they would draw round the pointer, its real
   * width (author, 3.2.4, as Photoshop shows its brush), where a press draws.
   */
  const brush = $derived((tool === 'ink' || tool === 'line') && pointer !== null && !movable && !activeHandle && gesture?.kind !== 'move' && gesture?.kind !== 'xform')

  function end(e: PointerEvent): void {
    if (!gesture || e.pointerId !== gesture.pointerId) return
    const g = gesture
    gesture = null
    if (g.kind === 'xform') {
      turnAt = null
      if (Math.hypot(g.to.x - g.from.x, g.to.y - g.from.y) * scale >= 2) onChangeMark(g.mark, transformed(g.original, dragged(g).m, g.handle === 'rotate'))
      return
    }
    if (g.kind === 'move') {
      const still = Math.hypot(g.dx, g.dy) * scale < 2
      if (!still) {
        onChangeMark(g.mark, moved(g.original, g.dx, g.dy))
      } else if (g.cycle) {
        // A second click on the chosen object picks the next one under the pointer.
        const hits = under(g.from)
        const at = hits.indexOf(g.mark)
        const next = hits.length > 0 ? hits[(at + 1) % hits.length]! : g.mark
        selectedMark = next
      }
      return
    }
    if (g.kind === 'ink') {
      if (g.points.length > 0) {
        const m = newMark('ink', g.points[0]!, g.points[0]!)
        if (m.kind === 'ink') onAddMark({ ...m, page: index, strokes: [g.points] })
      }
      return
    }
    const box = boxOf(g.a, g.b)
    const tiny = (box.width < 3 && box.height < 3) || (box.width * scale < 4 && box.height * scale < 4)
    if (tool === 'crop') {
      if (!tiny) crop = [box.x / page.width, box.y / page.height, (box.x + box.width) / page.width, (box.y + box.height) / page.height]
    } else if (tool === 'rect' || tool === 'ellipse' || tool === 'line') {
      if (!tiny) onAddMark({ ...newMark(tool, g.a, g.b), page: index })
    } else if (tool === 'text') {
      onAddMark({ ...newMark('text', g.a, g.a), page: index })
    }
  }

  /** A mark as it is shown now (moved, scaled or turned while being dragged). */
  function live(m: PdfMark, i: number): PdfMark {
    const g = gesture
    if (g?.kind === 'move' && g.mark === i) return moved(g.original, g.dx, g.dy)
    if (g?.kind === 'xform' && g.mark === i) return transformed(g.original, dragged(g).m, g.handle === 'rotate')
    return m
  }

  /** The chosen object's frame and handles as drawn: turning with a turn, following a scale. */
  const frame = $derived.by(() => {
    const m = selectedMark === null ? undefined : marks[selectedMark]
    if (!m || m.page !== index || selectedMark === null) return null
    const g = gesture
    const shown = live(m, selectedMark)
    // Lines and drawings are upright between gestures; while one turns them the frame turns along.
    const state: TransformState =
      g?.kind === 'xform' && g.mark === selectedMark && (g.handle === 'rotate' || m.kind === 'line' || m.kind === 'ink')
        ? { ...dragged(g), box: { x: g.start.box.x - FRAME, y: g.start.box.y - FRAME, width: g.start.box.width + FRAME * 2, height: g.start.box.height + FRAME * 2 } }
        : frameOf(shown, FRAME)
    const at = handlePoints(state, scale)
    return {
      state,
      outline: corners(state).map((c) => `${c.x},${c.y}`).join(' '),
      handles: handlesOf(shown, state).map((h) => at[h]),
      angle: (Math.atan2(state.m.b, state.m.a) * 180) / Math.PI,
    }
  })

  /**
   * The turn cursor (as the Editor's, author 2026-11-11): a short arc with a
   * head at each end, bent round the frame, pointing away from its middle.
   */
  const turnCursor = $derived.by(() => {
    if (activeHandle !== 'rotate' || !turnAt || !frame) return null
    const c = handlePoints(frame.state, scale).move
    const angle = Math.atan2(turnAt.y - c.y, turnAt.x - c.x)
    const u = 1 / scale
    const r = 10 * u
    const span = 0.8
    const head = 3.5 * u
    const cx = turnAt.x - Math.cos(angle) * r
    const cy = turnAt.y - Math.sin(angle) * r
    const end = (a: number) => [cx + Math.cos(a) * r, cy + Math.sin(a) * r] as const
    const [sx, sy] = end(angle - span)
    const [ex, ey] = end(angle + span)
    let d = `M${sx} ${sy}A${r} ${r} 0 0 1 ${ex} ${ey}`
    for (const side of [-1, 1]) {
      const a = angle + side * span
      const [px, py] = end(a)
      const tx = -Math.sin(a) * side
      const ty = Math.cos(a) * side
      const nx = Math.cos(a)
      const ny = Math.sin(a)
      d += `M${px - tx * head + nx * head} ${py - ty * head + ny * head}L${px} ${py}L${px - tx * head - nx * head} ${py - ty * head - ny * head}`
    }
    return d
  })

  function turn(m: PdfMark): string | undefined {
    if (!('rotation' in m) || !m.rotation) return undefined
    if (m.kind === 'text') return `rotate(${m.rotation} ${m.x} ${m.y})`
    const b = bounds(m)
    return `rotate(${m.rotation} ${b.x + b.width / 2} ${b.y + b.height / 2})`
  }

  /** What is being drawn, as it will come out: its width, colours and fill (author, 3.2.4), not a thin outline. */
  const preview = $derived.by((): PdfMark | null => {
    if (!gesture) return null
    if (gesture.kind === 'ink') {
      const m = newMark('ink', gesture.points[0]!, gesture.points[0]!)
      return m.kind === 'ink' ? { ...m, strokes: [gesture.points] } : null
    }
    if (gesture.kind === 'box' && (tool === 'rect' || tool === 'ellipse' || tool === 'line')) return newMark(tool, gesture.a, gesture.b)
    return null
  })
  const cropping = $derived(gesture?.kind === 'box' && tool === 'crop' ? boxOf(gesture.a, gesture.b) : null)
</script>

{#snippet drawn(m: PdfMark)}
  {#if m.kind === 'text'}
    <text
      x={m.x}
      y={m.y}
      font-size={m.size}
      font-family={fontFamily(m.font)}
      fill={css(m.color)}
      text-anchor={m.anchor === 'center' ? 'middle' : m.anchor === 'right' ? 'end' : 'start'}
      xml:space="preserve">{m.text}</text>
  {:else if m.kind === 'image'}
    <image href={ipc.fileUrl(m.path)} x={m.x} y={m.y} width={m.width} height={m.height} preserveAspectRatio="none" />
  {:else if m.kind === 'rect'}
    <rect x={m.x} y={m.y} width={m.width} height={m.height} fill={m.fill ? css(m.fill) : 'none'} stroke={m.stroke ? css(m.stroke) : 'none'} stroke-width={m.lineWidth} />
  {:else if m.kind === 'ellipse'}
    <ellipse cx={m.x + m.width / 2} cy={m.y + m.height / 2} rx={m.width / 2} ry={m.height / 2} fill={m.fill ? css(m.fill) : 'none'} stroke={m.stroke ? css(m.stroke) : 'none'} stroke-width={m.lineWidth} />
  {:else if m.kind === 'line'}
    <line x1={m.x1} y1={m.y1} x2={m.x2} y2={m.y2} stroke={css(m.color)} stroke-width={m.lineWidth} stroke-linecap="round" />
  {:else if m.kind === 'ink'}
    {#each m.strokes as s, k (k)}
      <polyline points={s.map((p) => p.join(',')).join(' ')} fill="none" stroke={css(m.color)} stroke-width={m.lineWidth} stroke-linecap="round" stroke-linejoin="round" />
    {/each}
  {/if}
{/snippet}

<!-- Moves and the release are followed on the window: pointer capture alone
     can be lost mid-gesture, and a drawing must still end where it was let go. -->
<svelte:window onpointermove={moveGesture} onpointerup={end} onpointercancel={end} />

<div class="area" bind:this={area} style:cursor={handleCursor} onpointerdown={downAround} role="presentation">
<ImageCanvas bind:this={canvas} bind:scale path={image} width={page.width} height={page.height} padding={24} fitKey={`${image}`}>
  <svg
    class="overlay"
    class:select={tool === 'select'}
    class:text={tool === 'text'}
    class:brushing={brush}
    class:movable={movable || gesture?.kind === 'move'}
    style:cursor={handleCursor}
    viewBox="0 0 {page.width} {page.height}"
    style:--line="{1.5 / scale}px"
    role="presentation"
    onpointerdown={down}
    onpointerleave={() => {
      pointer = null
      if (gesture?.kind !== 'xform') overHandle = null
    }}
  >
    {#if crop && tool === 'crop'}
      {@const [l, t, r, b] = crop}
      <path
        class="crop-shade"
        fill-rule="evenodd"
        d="M0 0H{page.width}V{page.height}H0Z M{l * page.width} {t * page.height}H{r * page.width}V{b * page.height}H{l * page.width}Z"
      />
      <rect class="crop" x={l * page.width} y={t * page.height} width={(r - l) * page.width} height={(b - t) * page.height} />
    {/if}

    {#each onPage as { m: original, i } (i)}
      {@const m = live(original, i)}
      <g
        class="mark"
        class:selected={selectedMark === i}
        opacity={m.opacity}
        transform={turn(m)}
      >
        {@render drawn(m)}
      </g>
    {/each}

    {#if frame}
      <g class="frame">
        <polygon class="outline" points={frame.outline} />
        {#each frame.handles as h, k (k)}
          <rect class="handle" x={h.x - HANDLE_PX / scale} y={h.y - HANDLE_PX / scale} width={(HANDLE_PX * 2) / scale} height={(HANDLE_PX * 2) / scale} transform="rotate({frame.angle} {h.x} {h.y})" />
        {/each}
      </g>
    {/if}

    {#if preview}
      <g class="mark" opacity={preview.opacity}>{@render drawn(preview)}</g>
    {/if}
    {#if cropping}
      <rect class="ghost" x={cropping.x} y={cropping.y} width={cropping.width} height={cropping.height} />
    {/if}
    {#if turnCursor}
      <g class="brush"><path class="dark" d={turnCursor} /><path class="light" d={turnCursor} /></g>
    {/if}
    {#if brush && pointer}
      {@const r = Math.max(lineWidth / 2, 0.5 / scale)}
      <g class="brush">
        <circle class="dark" cx={pointer[0]} cy={pointer[1]} {r} />
        <circle class="light" cx={pointer[0]} cy={pointer[1]} {r} />
        {#if r * scale < 6}
          <!-- Too small a ring to aim with: a cross marks the point. -->
          {@const arm = 5 / scale}
          <path class="dark" d="M{pointer[0] - arm} {pointer[1]}H{pointer[0] + arm}M{pointer[0]} {pointer[1] - arm}V{pointer[1] + arm}" />
          <path class="light" d="M{pointer[0] - arm} {pointer[1]}H{pointer[0] + arm}M{pointer[0]} {pointer[1] - arm}V{pointer[1] + arm}" />
        {/if}
      </g>
    {/if}
  </svg>
</ImageCanvas>
</div>

<style>
  .area {
    position: absolute;
    inset: 0;
  }

  .overlay {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    overflow: visible;
    cursor: crosshair;
  }

  .overlay.select {
    cursor: default;
  }

  .overlay.text {
    cursor: text;
  }

  /* The ring is the pointer. */
  .overlay.brushing {
    cursor: none;
  }

  .brush {
    pointer-events: none;
    fill: none;
  }

  .brush .dark {
    stroke: var(--pdf-cursor-dark);
    stroke-width: calc(var(--line) * 2);
  }

  .brush .light {
    stroke: var(--pdf-cursor-light);
    stroke-width: calc(var(--line) * 0.7);
  }

  /* Picking is done by distance in the script, not by what is under the pointer. */
  .mark {
    pointer-events: none;
  }

  .overlay.movable {
    cursor: move;
  }

  .frame {
    pointer-events: none;
  }

  .outline {
    fill: none;
    stroke: var(--accent);
    stroke-width: var(--line);
    stroke-dasharray: calc(var(--line) * 3);
  }

  .handle {
    fill: var(--pdf-cursor-light);
    stroke: var(--accent);
    stroke-width: var(--line);
  }

  .ghost {
    fill: var(--accent-soft);
    stroke: var(--accent);
    stroke-width: var(--line);
  }

  .crop-shade {
    fill: var(--pdf-redact);
    opacity: 0.5;
    pointer-events: none;
  }

  .crop {
    fill: none;
    stroke: var(--accent);
    stroke-width: calc(var(--line) * 1.5);
    pointer-events: none;
  }
</style>

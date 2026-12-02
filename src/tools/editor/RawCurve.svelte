<!--
  Camera Raw > Curve: the tone curve itself, to be dragged. A point curve for
  the whole colour and one for each channel (a click adds a point, dragging it
  out of the graph, a double click or Delete takes it away), and the parametric
  one, pulled up and down by its four zones. The line is drawn from the same
  table the shader reads (core/rawcurve.ts).
-->
<script lang="ts">
  import type { Snippet } from 'svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import { rawDefaults, type RawValues } from './core/cameraraw'
  import {
    addPoint,
    CURVE_IDS,
    CURVE_ZONES,
    curveTable,
    isLinear,
    LINEAR,
    movePoint,
    parametricFor,
    parametricTable,
    parametricZone,
    removable,
    removePoint,
    type CurveId,
    type CurvePoints,
    type CurveTab,
    type CurveZone,
    type ParametricValues,
    type RawCurves,
  } from './core/rawcurve'

  interface Props {
    tab: CurveTab
    curves: RawCurves
    values: RawValues
    /** Red, green and blue of what goes into the curves. */
    histogram: [Uint32Array, Uint32Array, Uint32Array] | null
    onCurve: (id: CurveId, points: CurvePoints) => void
    onSet: (key: string, value: number) => void
    onSettle: () => void
    /** The sliders of the parametric curve. */
    children: Snippet
  }

  let { tab = $bindable(), curves, values, histogram, onCurve, onSet, onSettle, children }: Props = $props()

  const TABS: readonly CurveTab[] = ['zones', ...CURVE_IDS]
  const COLORS: Record<CurveTab, string> = { zones: 'var(--lcd-text)', rgb: 'var(--lcd-text)', red: '#e2564e', green: '#4fbd5e', blue: '#5c88ee' }
  /** Room round the graph, in its own units, for the points at the corners. */
  const PAD = 8
  const VIEW = 255 + 2 * PAD
  /** How near the pointer takes a point, and how far out of the graph drops it, screen px. */
  const GRAB = 11
  const DROP = 26

  type Drag = { kind: 'point'; id: CurveId; base: CurvePoints; index: number; dx: number; dy: number; out: boolean } | { kind: 'zone'; zone: CurveZone; x: number; dy: number }

  let svg = $state<SVGSVGElement | null>(null)
  let picked = $state(-1)
  let hoverZone = $state<CurveZone | null>(null)
  let drag = $state.raw<Drag | null>(null)

  const zones = $derived(values as ParametricValues)
  const points = $derived(tab === 'zones' ? LINEAR : curves[tab])
  const table = $derived(tab === 'zones' ? parametricTable(zones) : curveTable(points))
  const selected = $derived(tab !== 'zones' && picked < points.length ? picked : -1)
  const zone = $derived(tab !== 'zones' ? null : drag?.kind === 'zone' ? drag.zone : hoverZone)
  const others = $derived(tab === 'zones' ? [] : CURVE_IDS.filter((id) => id !== tab && !isLinear(curves[id])))
  const straight = $derived(tab === 'zones' ? CURVE_ZONES.every((z) => values[z] === 0) : isLinear(points) && points.length === 2)

  function line(tbl: Float32Array): string {
    let d = ''
    for (let i = 0; i < 256; i++) d += `${i ? 'L' : 'M'}${i} ${(255 - Math.min(1, tbl[i]!) * 255).toFixed(2)}`
    return d
  }

  /** Everything the zone's slider can do, the other three left where they are. */
  function reach(z: CurveZone): string {
    const top = parametricTable({ ...zones, [z]: 100 })
    const bottom = parametricTable({ ...zones, [z]: -100 })
    let d = line(top)
    for (let i = 255; i >= 0; i--) d += `L${i} ${(255 - Math.min(1, bottom[i]!) * 255).toFixed(2)}`
    return `${d}Z`
  }

  const back = $derived.by(() => {
    if (!histogram) return ''
    const [r, g, b] = histogram
    const one = tab === 'red' ? r : tab === 'green' ? g : tab === 'blue' ? b : null
    const h = Array.from({ length: 256 }, (_, i) => (one ? one[i]! : r[i]! + g[i]! + b[i]!))
    const top = Math.max(1, ...h.slice(2, 254))
    return `M0 255${h.map((v, i) => `L${i} ${(255 - Math.sqrt(Math.min(1, v / top)) * 245).toFixed(1)}`).join('')}L255 255Z`
  })

  /** The pointer in the graph's units (0..255, up is brighter) and one px of it. */
  function at(e: MouseEvent): { x: number; y: number; px: number } {
    const r = svg!.getBoundingClientRect()
    const px = VIEW / r.width
    return { x: (e.clientX - r.left) * px - PAD, y: 255 + PAD - (e.clientY - r.top) * px, px }
  }

  function pointAt(x: number, y: number, px: number): number {
    let best = -1
    let near = GRAB * px
    points.forEach(([a, b], i) => {
      const d = Math.hypot(a - x, b - y)
      if (d <= near) [best, near] = [i, d]
    })
    return best
  }

  function down(e: PointerEvent): void {
    if (e.button !== 0) return
    const { x, y, px } = at(e)
    const on = table[Math.max(0, Math.min(255, Math.round(x)))]! * 255
    if (tab === 'zones') {
      const gx = Math.max(0, Math.min(1, x / 255))
      drag = { kind: 'zone', zone: parametricZone(gx), x: gx, dy: on - y }
    } else {
      let base = points
      let index = pointAt(x, y, px)
      if (index < 0) {
        // On the line the new point sits on it; elsewhere the curve comes to the pointer.
        const added = addPoint(base, x, Math.abs(on - y) <= GRAB * px ? on : y)
        if (added.index < 0) return
        base = added.points
        index = added.index
        onCurve(tab, base)
      }
      const [a, b] = base[index]!
      const held = Math.hypot(a - x, b - y) <= GRAB * px
      drag = { kind: 'point', id: tab, base, index, dx: held ? a - x : 0, dy: held ? b - y : 0, out: false }
      picked = index
    }
    svg!.setPointerCapture(e.pointerId)
  }

  function move(e: PointerEvent): void {
    const { x, y, px } = at(e)
    if (!drag) {
      hoverZone = tab === 'zones' ? parametricZone(Math.max(0, Math.min(1, x / 255))) : null
      return
    }
    if (drag.kind === 'zone') {
      onSet(drag.zone, parametricFor(zones, drag.zone, drag.x, (y + drag.dy) / 255))
      return
    }
    const far = Math.max(-x, x - 255, -y, y - 255) > DROP * px
    const out = far && removable(drag.base, drag.index)
    drag = { ...drag, out }
    picked = out ? -1 : drag.index
    onCurve(drag.id, out ? removePoint(drag.base, drag.index) : movePoint(drag.base, drag.index, x + drag.dx, y + drag.dy))
  }

  function up(): void {
    if (!drag) return
    drag = null
    onSettle()
  }

  function remove(index: number): void {
    if (tab === 'zones' || index < 0) return
    if (removable(points, index)) {
      onCurve(tab, removePoint(points, index))
      picked = -1
    } else {
      // An end goes back to its corner.
      const corner = index === 0 ? 0 : 255
      onCurve(tab, movePoint(points, index, corner, corner))
    }
    onSettle()
  }

  function removeAt(e: MouseEvent): void {
    e.preventDefault()
    if (drag) return
    const { x, y, px } = at(e)
    if (tab !== 'zones') return remove(pointAt(x, y, px))
    // As on a slider: a double click puts the zone back.
    if (e.type !== 'dblclick') return
    onSet(parametricZone(x / 255), 0)
    onSettle()
  }

  const ARROWS: Record<string, [number, number]> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, 1], ArrowDown: [0, -1] }

  function key(e: KeyboardEvent): void {
    if (tab === 'zones' || selected < 0 || e.ctrlKey || e.metaKey || e.altKey) return
    const step = ARROWS[e.key]
    if (!step && e.key !== 'Delete' && e.key !== 'Backspace') return
    e.preventDefault()
    e.stopPropagation()
    if (!step) return remove(selected)
    const [x, y] = points[selected]!
    const by = e.shiftKey ? 10 : 1
    onCurve(tab, movePoint(points, selected, x + step[0] * by, y + step[1] * by))
  }

  function typed(axis: 0 | 1, field: HTMLInputElement): void {
    if (tab === 'zones' || selected < 0) return
    const v = Number(field.value)
    const [x, y] = points[selected]!
    if (field.value.trim() !== '' && Number.isFinite(v)) {
      onCurve(tab, movePoint(points, selected, axis === 0 ? v : x, axis === 1 ? v : y))
      onSettle()
    }
    // Kept between its neighbours, the point may have stayed where it was.
    field.value = String(points[selected]![axis])
  }

  function reset(): void {
    if (tab === 'zones') {
      const start = rawDefaults()
      for (const z of CURVE_ZONES) onSet(z, start[z]!)
    } else onCurve(tab, LINEAR)
    picked = -1
    onSettle()
  }

  function show(next: CurveTab): void {
    tab = next
    picked = -1
    hoverZone = null
  }
</script>

<div class="tabs" role="group" aria-label={t('editor.raw.section.curve')}>
  {#each TABS as id (id)}
    <button class="btn small" aria-pressed={tab === id} title={t(id === 'zones' ? 'editor.raw.curve.zonesTip' : 'editor.raw.curve.pointsTip', { name: t(`editor.raw.curve.${id}`) })} aria-label={t(`editor.raw.curve.${id}`)} onclick={() => show(id)}>
      {#if id === 'zones'}
        <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true"><path d="M2 13.5C8 13.5 8 2.5 14 2.5" fill="none" stroke="currentColor" stroke-width="1.6" /></svg>
      {:else if id === 'rgb'}
        RGB
      {:else}
        <span class="dot" style:background={COLORS[id]}></span>
      {/if}
    </button>
  {/each}
</div>

<!-- The sliders and the Input and Output fields are the accessible way in; the
     graph itself answers the arrows and Delete for the picked point. -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<svg
  class="graph"
  class:zones={tab === 'zones'}
  bind:this={svg}
  viewBox="{-PAD} {-PAD} {VIEW} {VIEW}"
  role="application"
  aria-label={t(`editor.raw.curve.${tab}`)}
  tabindex="-1"
  onpointerdown={down}
  onpointermove={move}
  onpointerup={up}
  onpointercancel={up}
  onlostpointercapture={up}
  onpointerleave={() => (hoverZone = null)}
  ondblclick={removeAt}
  oncontextmenu={removeAt}
  onkeydown={key}
  onkeyup={(e) => ARROWS[e.key] && onSettle()}
>
  <path class="back" d={back} />
  <path class="grid" d="M0 0H255V255H0ZM63.75 0V255M127.5 0V255M191.25 0V255M0 63.75H255M0 127.5H255M0 191.25H255M0 255L255 0" />
  {#if zone}<path class="reach" d={reach(zone)} />{/if}
  {#each others as id (id)}
    <path class="curve other" style:stroke={COLORS[id]} d={line(curveTable(curves[id]))} />
  {/each}
  <path class="curve" style:stroke={COLORS[tab]} d={line(table)} />
  {#if tab !== 'zones'}
    {#each points as [x, y], i (i)}
      <circle class="point" class:picked={i === selected} style:stroke={COLORS[tab]} style:--c={COLORS[tab]} cx={x} cy={255 - y} r="5" />
    {/each}
  {/if}
</svg>

{#if tab === 'zones'}
  {@render children()}
{/if}

<div class="foot">
  {#if tab !== 'zones'}
    {#each [0, 1] as const as axis (axis)}
      <label>
        <span>{t(axis === 0 ? 'editor.raw.curve.input' : 'editor.raw.curve.output')}</span>
        <input class="value field" type="number" min="0" max="255" disabled={selected < 0} value={selected < 0 ? '' : points[selected]![axis]} onchange={(e) => typed(axis, e.currentTarget)} />
      </label>
    {/each}
  {/if}
  <button class="btn small" disabled={straight} title={t('editor.raw.curve.resetTip')} onclick={reset}>{t('editor.raw.reset')}</button>
</div>

<style>
  .tabs {
    display: flex;
    gap: 4px;
  }

  .tabs .btn {
    display: grid;
    flex: 1 1 0;
    place-items: center;
    min-width: 0;
    padding: 0;
  }

  .dot {
    width: 11px;
    height: 11px;
    border: 1px solid var(--steel-0);
    border-radius: 50%;
  }

  .graph {
    display: block;
    flex: none;
    width: 100%;
    aspect-ratio: 1;
    background: var(--steel-0);
    border: 1px solid var(--border-1);
    outline: none;
    cursor: crosshair;
    touch-action: none;
    user-select: none;
  }

  .graph.zones {
    cursor: ns-resize;
  }

  .graph:focus-visible {
    outline: 1px solid var(--accent);
    outline-offset: -1px;
  }

  .back {
    fill: var(--lcd-dim);
    opacity: 0.28;
  }

  .grid {
    fill: none;
    stroke: var(--lcd-dim);
    stroke-opacity: 0.35;
    vector-effect: non-scaling-stroke;
  }

  .reach {
    fill: var(--accent);
    opacity: 0.16;
  }

  .curve {
    fill: none;
    stroke-width: 1.75;
    stroke-linejoin: round;
    vector-effect: non-scaling-stroke;
  }

  .curve.other {
    stroke-width: 1;
    opacity: 0.55;
  }

  .point {
    fill: var(--steel-0);
    stroke-width: 1.5;
    vector-effect: non-scaling-stroke;
  }

  .point.picked {
    fill: var(--c);
  }

  .foot {
    display: flex;
    align-items: flex-end;
    gap: 8px;
  }

  /* Labels above: beside the fields they are cut off in half of the languages. */
  .foot label {
    display: flex;
    flex: none;
    flex-direction: column;
    gap: 2px;
    color: var(--text-1);
    font-size: var(--fs-xs);
    white-space: nowrap;
  }

  .value {
    flex: none;
    width: 46px;
    height: 20px;
    padding: 0 4px;
    text-align: right;
  }

  .foot .btn {
    flex: none;
    margin-left: auto;
  }
</style>

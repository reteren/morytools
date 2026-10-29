<!--
  Sign PDF: a signature drawn with the mouse or pen. Strokes are kept in a
  unit box (0..1 across the pad's width and height) so the placed signature
  can take any size.
-->
<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'

  let { strokes = $bindable(), color }: { strokes: [number, number][][]; color: string } = $props()

  const W = 260
  const H = 110
  let pad: SVGSVGElement
  let drawing: { pointerId: number; points: [number, number][] } | null = $state(null)

  function at(e: PointerEvent): [number, number] {
    const r = pad.getBoundingClientRect()
    return [Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)), Math.min(1, Math.max(0, (e.clientY - r.top) / r.height))]
  }

  function down(e: PointerEvent): void {
    if (e.button !== 0) return
    pad.setPointerCapture(e.pointerId)
    drawing = { pointerId: e.pointerId, points: [at(e)] }
  }

  function move(e: PointerEvent): void {
    if (drawing && e.pointerId === drawing.pointerId) drawing.points.push(at(e))
  }

  function up(e: PointerEvent): void {
    if (!drawing || e.pointerId !== drawing.pointerId) return
    strokes = [...strokes, drawing.points]
    drawing = null
  }

  const line = (s: [number, number][]) => s.map(([u, v]) => `${u * W},${v * H}`).join(' ')
</script>

<div class="wrap">
  <svg
    bind:this={pad}
    class="pad"
    viewBox="0 0 {W} {H}"
    role="img"
    aria-label={t('pdf.sign.pad')}
    onpointerdown={down}
    onpointermove={move}
    onpointerup={up}
    onpointercancel={up}
  >
    <line class="base" x1="16" y1={H - 24} x2={W - 16} y2={H - 24} />
    {#each strokes as s, i (i)}
      <polyline points={line(s)} stroke={color} />
    {/each}
    {#if drawing}<polyline points={line(drawing.points)} stroke={color} />{/if}
  </svg>
  <button class="btn ghost clear" disabled={strokes.length === 0} onclick={() => (strokes = [])}>{t('pdf.sign.clear')}</button>
</div>

<style>
  .wrap {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .pad {
    width: 100%;
    aspect-ratio: 260 / 110;
    border: 1px dashed var(--border-2);
    border-radius: var(--r-sm);
    background: var(--pdf-paper);
    cursor: crosshair;
    touch-action: none;
  }

  polyline {
    fill: none;
    stroke-width: 2.5;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .base {
    stroke: var(--border-2);
    stroke-width: 1;
  }

  .clear {
    align-self: flex-end;
    height: 26px;
  }
</style>

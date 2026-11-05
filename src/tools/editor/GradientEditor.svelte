<!-- Adapted from Regradient (MIT, reteren): two stop lanes and midpoint handles. -->
<script lang="ts">
  import ColorField from '../../lib/components/ColorField.svelte'
  import Dropdown from '../../lib/components/Dropdown.svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import {
    GRADIENT_PRESETS,
    sampleGradient,
    withOpacityEnds,
    type Gradient,
    type GradientStyle,
    type GradientValue,
    type Rgb,
  } from './core/gradient'

  let { value, onChange, mode = 'fill' }: { value: GradientValue; onChange: (next: GradientValue) => void; mode?: 'fill' | 'map' } = $props()
  let selected = $state<{ lane: 'color' | 'opacity'; index: number }>({ lane: 'color', index: 0 })
  let root: HTMLElement
  let ramp: HTMLDivElement

  const styles: GradientStyle[] = ['linear', 'radial', 'angle', 'reflected', 'diamond']
  const clamp = (n: number, min: number, max: number) => Math.max(min, Math.min(max, Number.isFinite(n) ? n : min))
  const selectedColor = $derived(selected.lane === 'color' ? value.gradient.colorStops[selected.index] : undefined)
  const selectedOpacity = $derived(selected.lane === 'opacity' ? value.gradient.opacityStops[selected.index] : undefined)
  const preview = $derived(Array.from({ length: 17 }, (_, i) => {
    const [r, g, b, a] = sampleGradient(value.gradient, i / 16)
    return `rgba(${r}, ${g}, ${b}, ${a}) ${(i / 16) * 100}%`
  }).join(', '))
  const midpoints = $derived.by(() => {
    const ordered = value.gradient.colorStops.map((stop, index) => ({ stop, index })).sort((a, b) => a.stop.position - b.stop.position)
    return ordered.slice(0, -1).map((a, i) => ({ index: a.index, position: a.stop.position + (ordered[i + 1]!.stop.position - a.stop.position) * (a.stop.midpoint ?? 0.5) }))
  })

  // The dialog's own undo (author, 2026-11-05: Ctrl+Z inside the gradient
  // editor). A burst of changes of one kind (a drag) is one step.
  let past: GradientValue[] = []
  let future: GradientValue[] = []
  let lastKind = ''
  let lastAt = 0

  function emit(next: GradientValue, kind: string): void {
    const now = performance.now()
    if (kind !== lastKind || now - lastAt > 600) {
      past = [...past.slice(-99), $state.snapshot(value) as GradientValue]
      future = []
    }
    lastKind = kind
    lastAt = now
    onChange(next)
  }

  function step(back: boolean): void {
    const from = back ? past : future
    const to = back ? future : past
    const next = from.at(-1)
    if (!next) return
    to.push($state.snapshot(value) as GradientValue)
    from.pop()
    lastKind = ''
    const n = selected.lane === 'color' ? next.gradient.colorStops.length : next.gradient.opacityStops.length
    if (selected.index >= n) selected = { lane: 'color', index: 0 }
    onChange(next)
  }

  // Older gradients without opacity stops get their two ends shown.
  $effect.pre(() => {
    if (value.gradient.opacityStops.length < 2) onChange({ ...value, gradient: withOpacityEnds(value.gradient) })
  })

  function changeGradient(gradient: Gradient, kind = 'stops'): void {
    emit({ ...value, gradient: withOpacityEnds(gradient) }, kind)
  }

  function changeParams(patch: Partial<GradientValue['params']>): void {
    emit({ ...value, params: { ...value.params, ...patch } }, `params:${Object.keys(patch).join()}`)
  }

  function changeStop(lane: 'color' | 'opacity', index: number, patch: Record<string, number | Rgb>): void {
    if (lane === 'color') {
      const colorStops = value.gradient.colorStops.map((stop, i) => i === index ? { ...stop, ...patch } : stop)
      changeGradient({ ...value.gradient, colorStops }, `${lane}${index}:${Object.keys(patch).join()}`)
    } else {
      const opacityStops = value.gradient.opacityStops.map((stop, i) => i === index ? { ...stop, ...patch } : stop)
      changeGradient({ ...value.gradient, opacityStops }, `${lane}${index}:${Object.keys(patch).join()}`)
    }
  }

  function colorBinding(): Rgb {
    return value.gradient.colorStops[selected.index]?.color ?? [0, 0, 0]
  }

  function changeColor(color: Rgb): void {
    if (selected.lane === 'color') changeStop('color', selected.index, { color })
  }

  function positionAt(clientX: number): number {
    const rect = ramp.getBoundingClientRect()
    return clamp((clientX - rect.left) / rect.width, 0, 1)
  }

  function addStop(lane: 'color' | 'opacity', e: PointerEvent): void {
    if (e.button !== 0 || e.target !== e.currentTarget) return
    const position = positionAt(e.clientX)
    const sample = sampleGradient(value.gradient, position)
    if (lane === 'color') {
      const colorStops = [...value.gradient.colorStops, { position, color: [sample[0], sample[1], sample[2]] as Rgb, midpoint: 0.5 }]
      selected = { lane, index: colorStops.length - 1 }
      changeGradient({ ...value.gradient, colorStops }, 'add')
    } else {
      const opacityStops = [...value.gradient.opacityStops, { position, alpha: sample[3], midpoint: 0.5 }]
      selected = { lane, index: opacityStops.length - 1 }
      changeGradient({ ...value.gradient, opacityStops }, 'add')
    }
  }

  function removeStop(lane: 'color' | 'opacity', index: number): void {
    if (lane === 'color') {
      if (value.gradient.colorStops.length <= 2) return
      changeGradient({ ...value.gradient, colorStops: value.gradient.colorStops.filter((_, i) => i !== index) }, 'remove')
    } else {
      if (value.gradient.opacityStops.length <= 2) return
      changeGradient({ ...value.gradient, opacityStops: value.gradient.opacityStops.filter((_, i) => i !== index) }, 'remove')
    }
    selected = { lane: 'color', index: 0 }
  }

  function dragStop(e: PointerEvent, lane: 'color' | 'opacity', index: number): void {
    if (e.button !== 0) return
    e.stopPropagation()
    e.preventDefault()
    const handle = e.currentTarget as HTMLElement
    handle.setPointerCapture(e.pointerId)
    selected = { lane, index }
    const move = (ev: PointerEvent) => changeStop(lane, index, { position: positionAt(ev.clientX) })
    const end = (ev: PointerEvent) => {
      const box = ramp.getBoundingClientRect()
      if (ev.clientY < box.top - box.height / 3 || ev.clientY > box.bottom + box.height / 3) removeStop(lane, index)
      handle.removeEventListener('pointermove', move)
      handle.removeEventListener('pointerup', end)
      handle.removeEventListener('pointercancel', end)
    }
    handle.addEventListener('pointermove', move)
    handle.addEventListener('pointerup', end)
    handle.addEventListener('pointercancel', end)
  }

  function dragMidpoint(e: PointerEvent, index: number): void {
    if (e.button !== 0) return
    e.stopPropagation()
    e.preventDefault()
    const handle = e.currentTarget as HTMLElement
    handle.setPointerCapture(e.pointerId)
    const move = (ev: PointerEvent) => {
      const a = value.gradient.colorStops[index]!
      const next = [...value.gradient.colorStops].filter((s) => s.position > a.position).sort((x, y) => x.position - y.position)[0]
      if (next) changeStop('color', index, { midpoint: clamp((positionAt(ev.clientX) - a.position) / (next.position - a.position), 0.05, 0.95) })
    }
    const end = () => {
      handle.removeEventListener('pointermove', move)
      handle.removeEventListener('pointerup', end)
      handle.removeEventListener('pointercancel', end)
    }
    handle.addEventListener('pointermove', move)
    handle.addEventListener('pointerup', end)
    handle.addEventListener('pointercancel', end)
  }

  function dialAngle(e: PointerEvent, dial: HTMLDivElement): void {
    const box = dial.getBoundingClientRect()
    const angle = Math.atan2(e.clientY - box.top - box.height / 2, e.clientX - box.left - box.width / 2) * 180 / Math.PI
    changeParams({ angle: Math.round((angle + 360) % 360) })
  }

  function dragDial(e: PointerEvent): void {
    if (e.button !== 0) return
    const dial = e.currentTarget as HTMLDivElement
    dial.setPointerCapture(e.pointerId)
    const move = (ev: PointerEvent) => dialAngle(ev, dial)
    const end = () => {
      dial.removeEventListener('pointermove', move)
      dial.removeEventListener('pointerup', end)
      dial.removeEventListener('pointercancel', end)
    }
    dial.addEventListener('pointermove', move)
    dial.addEventListener('pointerup', end)
    dial.addEventListener('pointercancel', end)
    dialAngle(e, dial)
  }

  /**
   * Runs before the Editor's own keys (capture), so Delete removes the selected
   * stop instead of clearing the layer, and Ctrl+Z / Ctrl+Y step this dialog.
   * Typing in a number field keeps its own keys.
   */
  function keydown(e: KeyboardEvent): void {
    if (!root?.isConnected || e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement) return
    const ctrl = e.ctrlKey || e.metaKey
    const k = e.code === 'KeyZ' ? 'z' : e.code === 'KeyY' ? 'y' : ''
    if (e.key === 'Delete' || e.key === 'Backspace') removeStop(selected.lane, selected.index)
    else if (ctrl && k) step(k === 'z' && !e.shiftKey)
    else return
    e.preventDefault()
    e.stopPropagation()
  }
</script>

<svelte:window onkeydowncapture={keydown} />
<section class="gradient-editor plate" bind:this={root} aria-label={t('editor.gradient.title')}>
  <div class="presets" role="group" aria-label={t('editor.gradient.presets')}>
    {#each GRADIENT_PRESETS as preset (preset.id)}
      <button class="btn" type="button" onclick={() => changeGradient($state.snapshot(preset.gradient), 'preset')}>{t(`editor.gradient.preset.${preset.id}`)}</button>
    {/each}
  </div>
  <p class="hint">{t('editor.gradient.hint')}</p>
  <div class="stop-ramp" bind:this={ramp}>
    <div class="opacity-lane" role="presentation" onpointerdown={(e) => addStop('opacity', e)}>
      {#each value.gradient.opacityStops as stop, i (i)}
        <button class="marker opacity" class:selected={selected.lane === 'opacity' && selected.index === i} type="button" style:left="{stop.position * 100}%" aria-label={t('editor.gradient.opacityStop', { n: i + 1 })} onpointerdown={(e) => dragStop(e, 'opacity', i)}></button>
      {/each}
    </div>
    <div class="bar" style:--gradient="linear-gradient(to right, {preview})" aria-label={t('editor.gradient.bar')}>
      {#each midpoints as midpoint (midpoint.index)}
        <button class="midpoint" type="button" style:left="{midpoint.position * 100}%" aria-label={t('editor.gradient.midpoint')} onpointerdown={(e) => dragMidpoint(e, midpoint.index)}></button>
      {/each}
    </div>
    <div class="color-lane" role="presentation" onpointerdown={(e) => addStop('color', e)}>
      {#each value.gradient.colorStops as stop, i (i)}
        <button class="marker color" class:selected={selected.lane === 'color' && selected.index === i} type="button" style:left="{stop.position * 100}%" style:--stop-color="rgb({stop.color.join(',')})" aria-label={t('editor.gradient.colorStop', { n: i + 1 })} onpointerdown={(e) => dragStop(e, 'color', i)}></button>
      {/each}
    </div>
  </div>
  <div class="stop-fields">
    <label><span class="label">{t('editor.gradient.position')}</span><input class="field" type="number" min="0" max="100" value={Math.round((selectedColor?.position ?? selectedOpacity?.position ?? 0) * 100)} onchange={(e) => changeStop(selected.lane, selected.index, { position: clamp(Number(e.currentTarget.value) / 100, 0, 1) })} /></label>
    {#if selectedOpacity}
      <label><span class="label">{t('editor.gradient.opacity')}</span><input class="field" type="number" min="0" max="100" value={Math.round(selectedOpacity.alpha * 100)} onchange={(e) => changeStop('opacity', selected.index, { alpha: clamp(Number(e.currentTarget.value) / 100, 0, 1) })} /></label>
    {/if}
    <button class="btn" type="button" disabled={(selected.lane === 'color' ? value.gradient.colorStops : value.gradient.opacityStops).length <= 2} onclick={() => removeStop(selected.lane, selected.index)}>{t('editor.gradient.deleteStop')}</button>
  </div>
  {#if selectedColor}
    <ColorField bind:color={colorBinding, changeColor} />
  {/if}
  {#if mode === 'fill'}
    <div class="fill-fields">
      <label><span class="label">{t('editor.gradient.style')}</span><Dropdown value={value.style} label={t('editor.gradient.style')} options={styles.map((style) => ({ value: style, label: t(`editor.gradient.style.${style}`) }))} onChange={(style) => emit({ ...value, style }, 'style')} /></label>
      <label><span class="label">{t('editor.gradient.angle')}</span><div class="dial well" role="slider" tabindex="0" aria-label={t('editor.gradient.angle')} aria-valuemin="0" aria-valuemax="359" aria-valuenow={Math.round(value.params.angle)} onpointerdown={dragDial} onkeydown={(e) => {
        if (e.key === 'ArrowLeft' || e.key === 'ArrowDown') changeParams({ angle: (value.params.angle + 359) % 360 })
        else if (e.key === 'ArrowRight' || e.key === 'ArrowUp') changeParams({ angle: (value.params.angle + 1) % 360 })
        else return
        e.preventDefault()
      }}><span class="needle" style:transform="rotate({value.params.angle}deg)"></span></div><input class="field" type="number" min="0" max="359" value={Math.round(value.params.angle)} onchange={(e) => changeParams({ angle: ((Number(e.currentTarget.value) % 360) + 360) % 360 })} /></label>
      <label><span class="label">{t('editor.gradient.scale')}</span><input class="field" type="number" min="10" max="1000" value={value.params.scale} onchange={(e) => changeParams({ scale: clamp(Number(e.currentTarget.value), 10, 1000) })} /></label>
      <label><span class="label">{t('editor.gradient.reverse')}</span><input type="checkbox" checked={value.params.reverse} onchange={(e) => changeParams({ reverse: e.currentTarget.checked })} /></label>
    </div>
  {:else}
    <label class="map-reverse"><span class="label">{t('editor.gradient.reverse')}</span><input type="checkbox" checked={value.params.reverse} onchange={(e) => changeParams({ reverse: e.currentTarget.checked })} /></label>
  {/if}
</section>

<style>
  .gradient-editor { display: flex; flex-direction: column; gap: var(--grid-gap); padding: var(--grid-pad); min-width: 0; }
  .presets { display: flex; flex-wrap: wrap; gap: var(--grid-gap); }
  .hint { margin: 0; color: var(--text-2); font-size: var(--fs-sm); }
  .stop-ramp { position: relative; margin-inline: var(--beam); }
  .opacity-lane, .color-lane { position: relative; height: var(--group-header-h); cursor: crosshair; }
  .bar { position: relative; height: var(--group-header-h); background: var(--gradient), repeating-conic-gradient(var(--steel-4) 0 25%, var(--steel-2) 0 50%) 0 0 / var(--beam) var(--beam); box-shadow: var(--sunken); }
  .marker { position: absolute; z-index: 1; width: var(--beam); height: calc(var(--beam) * 1.5); padding: 0; border: 0; background: var(--tx-plate) center / 256px 256px var(--steel-3); box-shadow: var(--raised); transform: translateX(-50%); cursor: ew-resize; touch-action: none; }
  .marker.selected { outline: var(--bevel) solid var(--hazard); outline-offset: var(--bevel); }
  .marker.opacity { bottom: 0; clip-path: polygon(0 0, 100% 0, 50% 100%); }
  .marker.color { top: 0; clip-path: polygon(50% 0, 100% 100%, 0 100%); background: var(--stop-color); }
  .midpoint { position: absolute; top: 50%; width: var(--beam); height: var(--beam); padding: 0; border: var(--bevel) solid var(--steel-0); background: var(--steel-5); transform: translate(-50%, -50%) rotate(45deg); cursor: ew-resize; touch-action: none; }
  .stop-fields, .fill-fields { display: flex; flex-wrap: wrap; gap: var(--grid-gap); align-items: center; }
  label { display: flex; align-items: center; gap: var(--grid-gap); }
  .field { width: calc(var(--group-header-h) * 2); }
  .dial { position: relative; width: calc(var(--group-header-h) * 2); height: calc(var(--group-header-h) * 2); border-radius: var(--r-pill); cursor: crosshair; touch-action: none; }
  .needle { position: absolute; inset: 50% auto auto 50%; width: calc(var(--group-header-h) * 0.8); height: var(--bevel); transform-origin: left center; background: var(--hazard); pointer-events: none; }
  .map-reverse { align-self: flex-start; }
</style>

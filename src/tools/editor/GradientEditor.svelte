<!-- Adapted from Regradient (MIT, reteren): two stop lanes and midpoint handles. -->
<script lang="ts">
  import { open } from '@tauri-apps/plugin-dialog'
  import { onMount } from 'svelte'
  import ColorField from '../../lib/components/ColorField.svelte'
  import Dropdown from '../../lib/components/Dropdown.svelte'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { app, saveSettingsSoon, toast } from '../../lib/stores/app.svelte'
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

  // ---- .grd presets (author, 2026-11-05) -------------------------------------
  // A folder of Photoshop .grd files (settings: editor.gradientFolder, default
  // Documents\morytools\Gradients) is listed under the built-in presets, for
  // gradients and gradient maps alike. Save writes the current gradient there
  // as a .grd Photoshop opens; Import copies other .grd files in.
  let folder = $state('')
  let presets = $state<ipc.GradientPreset[]>([])
  let picked = $state<string | null>(null)
  let naming = $state<string | null>(null)

  const presetKey = (p: ipc.GradientPreset) => `${p.file}#${p.index}`
  const pickedPreset = $derived(presets.find((p) => presetKey(p) === picked))

  function swatch(g: Gradient): string {
    const stops = Array.from({ length: 9 }, (_, i) => {
      const [r, gr, b, a] = sampleGradient(g, i / 8)
      return `rgba(${r}, ${gr}, ${b}, ${a}) ${(i / 8) * 100}%`
    })
    return `linear-gradient(to right, ${stops.join(', ')})`
  }

  async function loadPresets(): Promise<void> {
    try {
      const r = await ipc.editorGradientPresets(app.settings?.editor?.gradientFolder ?? null)
      folder = r.folder
      presets = r.presets
      if (r.broken.length > 0) toast(t('editor.gradient.broken', { count: r.broken.length }))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  onMount(() => void loadPresets())

  function usePreset(p: ipc.GradientPreset): void {
    picked = presetKey(p)
    selected = { lane: 'color', index: 0 }
    changeGradient($state.snapshot(p.gradient) as Gradient, 'preset')
  }

  async function chooseFolder(): Promise<void> {
    const dir = await open({ directory: true, defaultPath: folder || undefined })
    if (typeof dir !== 'string' || !app.settings) return
    app.settings.editor = { ...(app.settings.editor ?? {}), gradientFolder: dir }
    saveSettingsSoon()
    picked = null
    try {
      const r = await ipc.editorGradientPresets(dir)
      folder = r.folder
      presets = r.presets
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function importFiles(): Promise<void> {
    const files = await open({ multiple: true, filters: [{ name: t('editor.gradient.importFilter'), extensions: ['grd'] }] })
    const list = Array.isArray(files) ? files : typeof files === 'string' ? [files] : []
    if (list.length === 0) return
    try {
      const n = await ipc.editorImportGradients(list, folder || null)
      toast(t('editor.gradient.imported', { count: n }))
      await loadPresets()
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function savePreset(): Promise<void> {
    const name = (naming ?? '').trim() || t('editor.gradient.newName')
    naming = null
    try {
      const path = await ipc.editorSaveGradient(name, withOpacityEnds($state.snapshot(value.gradient) as Gradient), folder || null)
      toast(t('editor.gradient.saved', { path }))
      await loadPresets()
      const mine = presets.find((p) => p.file === path)
      if (mine) picked = presetKey(mine)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  const clamp = (n: number, min: number, max: number) => Math.max(min, Math.min(max, Number.isFinite(n) ? n : min))
  const opacityGray = (alpha: number) => {
    const value = Math.round(255 * (1 - clamp(alpha, 0, 1)))
    return `rgb(${value}, ${value}, ${value})`
  }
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
<section class="gradient-editor" bind:this={root} aria-label={t('editor.gradient.title')}>
  <div class="library-slot">
    <div class="library well" role="listbox" aria-label={t('editor.gradient.presets')}>
      {#each GRADIENT_PRESETS as preset (preset.id)}
        <button class="swatch" type="button" role="option" aria-selected={picked === preset.id} class:on={picked === preset.id} title={`${t(`editor.gradient.preset.${preset.id}`)} · ${t('editor.gradient.builtIn')}`} style:--swatch={swatch(preset.gradient)} onclick={() => { picked = preset.id; changeGradient($state.snapshot(preset.gradient), 'preset') }}></button>
      {/each}
      {#each presets as preset (presetKey(preset))}
        <button class="swatch" type="button" role="option" aria-selected={picked === presetKey(preset)} class:on={picked === presetKey(preset)} title={preset.name} style:--swatch={swatch(preset.gradient)} onclick={() => usePreset(preset)}></button>
      {/each}
      {#if presets.length === 0}<span class="empty">{t('editor.gradient.empty')}</span>{/if}
    </div>
  </div>
  <div class="library-actions">
    {#if naming !== null}
      <!-- svelte-ignore a11y_autofocus -->
      <input class="field name" aria-label={t('editor.gradient.presetName')} placeholder={t('editor.gradient.newName')} bind:value={naming} autofocus onkeydown={(e) => { if (e.key === 'Enter') void savePreset(); else if (e.key === 'Escape') { e.stopPropagation(); e.preventDefault(); naming = null } }} />
      <button class="btn primary" type="button" onclick={() => void savePreset()}>{t('editor.gradient.save')}</button>
      <button class="btn primary" type="button" onclick={() => (naming = null)}>{t('editor.gradient.cancel')}</button>
    {:else}
      <button class="btn primary" type="button" title={t('editor.gradient.saveAsTip')} onclick={() => (naming = pickedPreset?.name ?? '')}>{t('editor.gradient.saveAs')}</button>
      <button class="btn primary" type="button" title={t('editor.gradient.importTip')} onclick={() => void importFiles()}>{t('editor.gradient.import')}</button>
      <button class="btn primary" type="button" title={t('editor.gradient.changeFolderTip')} onclick={() => void chooseFolder()}>{t('editor.gradient.changeFolder')}</button>
    {/if}
  </div>
  <div class="stop-ramp" bind:this={ramp}>
    <div class="opacity-lane" role="presentation" onpointerdown={(e) => addStop('opacity', e)}>
      {#each value.gradient.opacityStops as stop, i (i)}
        <button class="marker opacity" class:selected={selected.lane === 'opacity' && selected.index === i} type="button" style:left="{stop.position * 100}%" style:--stop-gray={opacityGray(stop.alpha)} aria-label={t('editor.gradient.opacityStop', { n: i + 1 })} onpointerdown={(e) => dragStop(e, 'opacity', i)}></button>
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
    {#if selectedOpacity}
      <label class="slider"><span class="label">{t('editor.gradient.opacity')}</span><input type="range" min="0" max="100" step="1" value={Math.round(selectedOpacity.alpha * 100)} oninput={(e) => changeStop('opacity', selected.index, { alpha: clamp(Number(e.currentTarget.value) / 100, 0, 1) })} /><input class="field" type="number" min="0" max="100" value={Math.round(selectedOpacity.alpha * 100)} onchange={(e) => changeStop('opacity', selected.index, { alpha: clamp(Number(e.currentTarget.value) / 100, 0, 1) })} /></label>
    {/if}
    <button class="btn primary" type="button" disabled={(selected.lane === 'color' ? value.gradient.colorStops : value.gradient.opacityStops).length <= 2} onclick={() => removeStop(selected.lane, selected.index)}>{t('editor.gradient.deleteStop')}</button>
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
      }} onwheel={(e) => {
        e.preventDefault()
        changeParams({ angle: (value.params.angle - Math.sign(e.deltaY || e.deltaX) * (e.shiftKey ? 10 : 1) + 360) % 360 })
      }}><span class="needle" style:transform="rotate({value.params.angle}deg)"></span></div><input class="field" type="number" min="0" max="359" value={Math.round(value.params.angle)} onchange={(e) => changeParams({ angle: ((Number(e.currentTarget.value) % 360) + 360) % 360 })} /></label>
      <label class="slider"><span class="label">{t('editor.gradient.scale')}</span><input type="range" min="10" max="1000" step="1" value={value.params.scale} oninput={(e) => changeParams({ scale: clamp(Number(e.currentTarget.value), 10, 1000) })} /><input class="field" type="number" min="10" max="1000" value={value.params.scale} onchange={(e) => changeParams({ scale: clamp(Number(e.currentTarget.value), 10, 1000) })} /></label>
      <label><span class="label">{t('editor.gradient.reverse')}</span><input type="checkbox" checked={value.params.reverse} onchange={(e) => changeParams({ reverse: e.currentTarget.checked })} /></label>
    </div>
  {:else}
    <label class="map-reverse"><span class="label">{t('editor.gradient.reverse')}</span><input type="checkbox" checked={value.params.reverse} onchange={(e) => changeParams({ reverse: e.currentTarget.checked })} /></label>
  {/if}
</section>

<style>
  /* No plate of its own: it sits straight on the dialog's rusted sheet (2.6.8, author). */
  .gradient-editor { display: flex; flex-direction: column; gap: var(--grid-gap); min-width: 0; }
  /* Swatches like Photoshop's preset grid: the ramp itself, name on hover. */
  .library-slot { position: relative; height: calc(var(--group-header-h) * 0.9 + 8px); }
  .library { position: absolute; z-index: 5; inset: 0 0 auto; display: flex; flex-wrap: wrap; align-content: flex-start; gap: 4px; height: calc(var(--group-header-h) * 0.9 + 8px); padding: 4px; box-sizing: border-box; overflow: hidden; }
  .library:hover { height: auto; max-height: calc(var(--group-header-h) * 0.9 * 7 + 4px * 6 + 8px); overflow-y: auto; }
  .swatch { flex: none; width: calc(var(--group-header-h) * 1.6); height: calc(var(--group-header-h) * 0.9); padding: 0; border: 0; background: var(--swatch), repeating-conic-gradient(var(--steel-4) 0 25%, var(--steel-2) 0 50%) 0 0 / 8px 8px; box-shadow: 0 0 0 1px var(--steel-0); cursor: pointer; }
  .swatch:hover { box-shadow: 0 0 0 1px var(--text-2); }
  .swatch.on { outline: var(--bevel) solid var(--hazard); outline-offset: 1px; }
  .empty { padding: 4px; color: var(--text-3); font-size: var(--fs-sm); }
  .library-actions { display: flex; flex-wrap: wrap; gap: var(--grid-gap); align-items: center; }
  .library-actions .name { flex: 1; min-width: 140px; width: auto; }
  .stop-ramp { position: relative; margin-inline: var(--beam); }
  .opacity-lane, .color-lane { position: relative; height: var(--group-header-h); cursor: crosshair; }
  .bar { position: relative; height: var(--group-header-h); background: var(--gradient), repeating-conic-gradient(var(--steel-4) 0 25%, var(--steel-2) 0 50%) 0 0 / var(--beam) var(--beam); box-shadow: var(--sunken); }
  /* Stops (2.7.5, author): small polished iron tags, no rust, lit along a
     sheen; a round window in the middle shows the stop: its colour, or the
     opacity as grey (black = opaque). The tag points at the bar. */
  .marker { --stop: var(--stop-color, var(--stop-gray)); --ring: var(--steel-0); position: absolute; z-index: 1; width: 14px; height: 20px; padding: 0; border: 0; background: var(--steel-0); transform: translateX(-50%); cursor: ew-resize; touch-action: none; }
  .marker::after { content: ''; position: absolute; inset: 1px; clip-path: inherit; background: radial-gradient(circle at 50% var(--eye), var(--stop) 0 3px, var(--ring) 3.5px 4.5px, rgb(255 255 255 / 0.55) 5px, transparent 5.5px), linear-gradient(160deg, rgb(255 255 255 / 0.65) 0 12%, transparent 30%), linear-gradient(to right, var(--steel-2) 0, var(--steel-5) 30%, var(--steel-4) 45%, var(--steel-3) 70%, var(--steel-1) 100%); }
  .marker.selected { --ring: var(--hazard); }
  .marker.opacity { --eye: 6px; bottom: 0; clip-path: polygon(0 0, 100% 0, 100% 62%, 50% 100%, 0 62%); }
  .marker.color { --eye: calc(100% - 6px); top: 0; clip-path: polygon(50% 0, 100% 38%, 100% 100%, 0 100%, 0 38%); }
  .midpoint { position: absolute; top: 50%; width: var(--beam); height: var(--beam); padding: 0; border: var(--bevel) solid var(--steel-0); background: var(--steel-5); transform: translate(-50%, -50%) rotate(45deg); cursor: ew-resize; touch-action: none; }
  .stop-fields, .fill-fields { display: flex; flex-wrap: wrap; gap: var(--grid-gap); align-items: center; }
  label { display: flex; flex-wrap: wrap; align-items: center; gap: var(--grid-gap); min-width: 0; }
  .field { width: calc(var(--group-header-h) * 2); }
  .slider { flex: 1 1 calc(var(--group-header-h) * 8); flex-wrap: nowrap; }
  .slider input[type='range'] { flex: 1; min-width: calc(var(--group-header-h) * 3); }
  .dial { position: relative; width: calc(var(--group-header-h) * 2); height: calc(var(--group-header-h) * 2); border-radius: var(--r-pill); cursor: crosshair; touch-action: none; }
  .needle { position: absolute; inset: 50% auto auto 50%; width: calc(var(--group-header-h) * 0.8); height: var(--bevel); transform-origin: left center; background: var(--hazard); pointer-events: none; }
  .map-reverse { align-self: flex-start; }
</style>

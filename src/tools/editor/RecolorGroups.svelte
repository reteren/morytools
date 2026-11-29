<!--
  Image > Recolor: the layer's colour groups as ramps, old and new, and under
  them the editor of the selected group (a colour, or a gradient from the
  built-in presets and the .grd folder the Gradient dialog uses).
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import ColorField from '../../lib/components/ColorField.svelte'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { app, toast } from '../../lib/stores/app.svelte'
  import { GRADIENT_PRESETS, sampleGradient, type Gradient, type Rgb } from './core/gradient'
  import type { RecolorGroup, RecolorTarget } from './core/recolor'

  let {
    groups,
    targets,
    selected,
    rampAfter,
    onTarget,
    onSelect,
    onFocus,
  }: {
    groups: RecolorGroup[]
    targets: readonly (RecolorTarget | null)[]
    selected: number
    rampAfter: (group: number) => Rgb[]
    onTarget: (group: number, target: RecolorTarget | null) => void
    onSelect: (group: number) => void
    onFocus: (group: number | null) => void
  } = $props()

  // Only opaque gradients: a group is recoloured, its pixels' alpha stays.
  const builtIn = GRADIENT_PRESETS.filter((p) => p.id !== 'transparent')
  let library = $state<ipc.GradientPreset[]>([])
  let mode = $state<'color' | 'gradient'>('color')

  onMount(async () => {
    try {
      library = (await ipc.editorGradientPresets(app.settings?.editor?.gradientFolder ?? null)).presets
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  })

  const group = $derived(groups[selected])
  const target = $derived(targets[selected] ?? null)

  $effect(() => {
    void selected
    const now = targets[selected]
    if (now) mode = now.kind
  })

  const steps = (ramp: Rgb[]): string => {
    if (ramp.length === 0) return 'none'
    const stops = ramp.map(([r, g, b], i) => `rgb(${r} ${g} ${b}) ${(i / ramp.length) * 100}% ${((i + 1) / ramp.length) * 100}%`)
    return `linear-gradient(to right, ${stops.join(', ')})`
  }

  function swatch(g: Gradient): string {
    const stops = Array.from({ length: 9 }, (_, i) => {
      const [r, gr, b] = sampleGradient(g, i / 8)
      return `rgb(${r} ${gr} ${b}) ${(i / 8) * 100}%`
    })
    return `linear-gradient(to right, ${stops.join(', ')})`
  }

  const pickedGradient = (g: Gradient) => target?.kind === 'gradient' && JSON.stringify(target.gradient) === JSON.stringify(g)
  const useGradient = (g: Gradient) => onTarget(selected, { kind: 'gradient', gradient: $state.snapshot(g) as Gradient })
</script>

<div class="list well" role="group" aria-label={t('editor.recolor.groups')} onpointerleave={() => onFocus(null)}>
  {#each groups as g, i (g.id)}
    <div class="row" class:on={i === selected} role="presentation" onpointerenter={() => onFocus(i)}>
      <button class="pick" type="button" aria-pressed={i === selected} title={t('editor.recolor.groupTip')} onclick={() => onSelect(i)}>
        <span class="ramp" style:background={steps(g.ramp)}></span>
        <span class="arrow" aria-hidden="true">→</span>
        {#if targets[i]}
          <span class="ramp" style:background={steps(rampAfter(i))}></span>
        {:else}
          <span class="same">{t('editor.recolor.unchanged')}</span>
        {/if}
        <span class="share">{g.share < 0.01 ? '<1' : Math.round(g.share * 100)}%</span>
      </button>
      <button class="reset" type="button" disabled={!targets[i]} title={t('editor.recolor.resetGroup')} aria-label={t('editor.recolor.resetGroup')} onclick={() => onTarget(i, null)}>×</button>
    </div>
  {/each}
</div>

{#if group}
  <div class="modes" role="group" aria-label={t('editor.recolor.mode')}>
    <button class="btn small" type="button" aria-pressed={mode === 'color'} onclick={() => (mode = 'color')}>{t('editor.recolor.modeColor')}</button>
    <button class="btn small" type="button" aria-pressed={mode === 'gradient'} onclick={() => (mode = 'gradient')}>{t('editor.recolor.modeGradient')}</button>
  </div>
  {#if mode === 'color'}
    {#key group.id}
      <ColorField bind:color={() => (target?.kind === 'color' ? target.color : group.base), (color) => onTarget(selected, { kind: 'color', color: [...color] })} squareHeight={104} />
    {/key}
  {:else}
    <div class="library well" role="listbox" aria-label={t('editor.gradient.presets')}>
      {#each builtIn as p (p.id)}
        <button class="swatch" class:on={pickedGradient(p.gradient)} type="button" role="option" aria-selected={pickedGradient(p.gradient)} title={t(`editor.gradient.preset.${p.id}`)} style:--swatch={swatch(p.gradient)} onclick={() => useGradient(p.gradient)}></button>
      {/each}
      {#each library as p (`${p.file}#${p.index}`)}
        <button class="swatch" class:on={pickedGradient(p.gradient)} type="button" role="option" aria-selected={pickedGradient(p.gradient)} title={p.name} style:--swatch={swatch(p.gradient)} onclick={() => useGradient(p.gradient)}></button>
      {/each}
    </div>
  {/if}
{/if}

<style>
  .list {
    display: flex;
    flex-direction: column;
    gap: 1px;
    max-height: 196px;
    padding: 3px;
    overflow-y: auto;
    background: var(--well-0);
    box-shadow: var(--sunken);
  }

  .row {
    display: flex;
    flex: none;
    align-items: stretch;
  }

  .row.on {
    background: var(--well-3);
    box-shadow: inset 2px 0 0 var(--hazard);
  }

  .row.on .arrow,
  .row.on .same,
  .row.on .share {
    color: var(--text-bright);
  }

  .row:not(.on):hover {
    background: var(--well-2);
  }

  .pick {
    display: grid;
    flex: 1;
    grid-template-columns: 1fr 14px 1fr 34px;
    gap: 6px;
    align-items: center;
    min-width: 0;
    height: 28px;
    padding: 0 4px 0 7px;
    border: 0;
    color: var(--text-2);
    background: none;
    cursor: pointer;
  }

  .ramp {
    height: 16px;
    box-shadow: 0 0 0 1px var(--steel-0);
  }

  .arrow {
    text-align: center;
    color: var(--text-2);
  }

  .same {
    overflow: hidden;
    font-size: var(--fs-xs, 11px);
    text-align: left;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-2);
  }

  .share {
    font-size: var(--fs-xs, 11px);
    font-variant-numeric: tabular-nums;
    text-align: right;
    color: var(--text-2);
  }

  .reset {
    flex: none;
    width: 24px;
    padding: 0;
    border: 0;
    color: var(--text-2);
    background: none;
    cursor: pointer;
  }

  .reset:hover:not(:disabled) {
    color: var(--text-1);
  }

  .reset:disabled {
    visibility: hidden;
  }

  .modes {
    display: flex;
    gap: 4px;
  }

  .library {
    display: flex;
    flex-wrap: wrap;
    align-content: flex-start;
    gap: 5px;
    height: 150px;
    padding: 6px;
    overflow-y: auto;
    background: var(--well-0);
    box-shadow: var(--sunken);
  }

  .swatch {
    flex: none;
    width: calc(var(--group-header-h) * 1.6);
    height: calc(var(--group-header-h) * 0.9);
    padding: 0;
    border: 0;
    background: var(--swatch);
    box-shadow: 0 0 0 1px var(--steel-0);
    cursor: pointer;
  }

  .swatch:hover {
    box-shadow: 0 0 0 1px var(--text-2);
  }

  .swatch.on {
    outline: var(--bevel) solid var(--hazard);
    outline-offset: 1px;
  }
</style>

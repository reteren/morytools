<!--
  Filter > Camera Raw: the develop sliders in the panel it shares with
  Glitchery (AdjustPanel.svelte). The curve is drawn and dragged
  (RawCurve.svelte).
-->
<script lang="ts">
  import { untrack } from 'svelte'
  import Dropdown from '../../lib/components/Dropdown.svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import AdjustKnob from './AdjustKnob.svelte'
  import AdjustPanel from './AdjustPanel.svelte'
  import { RAW_BAND_COLORS, RAW_BANDS, RAW_SECTIONS, RAW_WHEELS, rawKnobVisible, type RawKnob, type RawValues } from './core/cameraraw'
  import type { Histogram } from './core/paneleffect'
  import { CURVE_ZONES, curvesLinear, type CurveId, type CurvePoints, type CurveTab, type RawCurves } from './core/rawcurve'
  import RawCurve from './RawCurve.svelte'

  interface Props {
    values: RawValues
    curves: RawCurves
    off: ReadonlySet<string>
    histogram: Histogram | null
    /** Of what goes into the curves. */
    curveHistogram: Histogram | null
    picking: boolean
    before: boolean
    canApply: boolean
    onSet: (key: string, value: number) => void
    onCurve: (id: CurveId, points: CurvePoints) => void
    onSettle: () => void
    onToggle: (section: string) => void
    onAuto: () => void
    onWhite: (mode: 'asShot' | 'auto') => void
    onPick: () => void
    onBefore: (hold: boolean) => void
    onReset: () => void
    onCancel: () => void
    onApply: () => void
  }

  let { values, curves, off, histogram, curveHistogram, picking, before, canApply, onSet, onCurve, onSettle, onToggle, onAuto, onWhite, onPick, onBefore, onReset, onCancel, onApply }: Props = $props()

  let mixerTab = $state<'hue' | 'sat' | 'lum'>('hue')
  let wheel = $state<(typeof RAW_WHEELS)[number]>('sh')
  // A layer developed with the four zones alone opens on them.
  let curveTab = $state<CurveTab>(untrack(() => (curvesLinear(curves) && CURVE_ZONES.some((z) => values[z] !== 0) ? 'zones' : 'rgb')))

  const knobs = new Map(RAW_SECTIONS.flatMap((s) => s.knobs).map((k) => [k.key, k]))
  const whiteMode = $derived(values.temperature === 0 && values.tint === 0 ? 'asShot' : 'custom')

  const knobsOf = (id: string): RawKnob[] => RAW_SECTIONS.find((s) => s.id === id)!.knobs
  const shared = $derived({ values, names: 'editor.raw', onSet, onSettle })
</script>

<AdjustPanel title={t('editor.raw.title')} names="editor.raw" sections={RAW_SECTIONS} folded={['curve', 'mixer', 'grading', 'detail', 'halftone']} {off} {histogram} {before} {canApply} {onToggle} {onBefore} {onReset} {onCancel} {onApply}>
  {#snippet tools()}
    <button class="btn small" title={t('editor.raw.autoTip')} onclick={onAuto}>{t('editor.raw.auto')}</button>
  {/snippet}
  {#snippet body(id)}
    {#if id === 'color'}
      <div class="white">
        <span class="name">{t('editor.raw.whiteBalance')}</span>
        <Dropdown
          value={whiteMode}
          label={t('editor.raw.whiteBalance')}
          options={[
            { value: 'asShot', label: t('editor.raw.asShot') },
            { value: 'auto', label: t('editor.raw.autoWhite') },
            ...(whiteMode === 'custom' ? [{ value: 'custom', label: t('editor.raw.custom') }] : []),
          ]}
          onChange={(v) => v !== 'custom' && onWhite(v as 'asShot' | 'auto')}
        />
        <button class="btn small pick" aria-pressed={picking} title={t('editor.raw.pickTip')} aria-label={t('editor.raw.pickTip')} onclick={onPick}>
          <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true"><path d="m9.5 3.5 3 3M2.5 13.5l1-3 6-6 2 2-6 6-3 1Z" fill="none" stroke="currentColor" stroke-width="1.3" /></svg>
        </button>
      </div>
    {/if}
    {#if id === 'curve'}
      <RawCurve bind:tab={curveTab} {curves} {values} histogram={curveHistogram} {onCurve} {onSet} {onSettle}>
        {#each knobsOf(id) as k (k.key)}<AdjustKnob knob={k} {...shared} />{/each}
      </RawCurve>
    {:else if id === 'mixer'}
      <div class="tabs" role="group">
        {#each ['hue', 'sat', 'lum'] as const as tab (tab)}
          <button class="btn small" aria-pressed={mixerTab === tab} onclick={() => (mixerTab = tab)}>{t(`editor.raw.mixer.${tab}`)}</button>
        {/each}
      </div>
      {#each RAW_BANDS as band, i (band)}
        <AdjustKnob knob={knobs.get(`${mixerTab}${i}`)!} label={t(`editor.raw.band.${band}`)} track={`linear-gradient(to right, #6e6e70, ${RAW_BAND_COLORS[i]})`} {...shared} />
      {/each}
    {:else if id === 'grading'}
      <div class="tabs" role="group">
        {#each RAW_WHEELS as w (w)}
          <button class="btn small" aria-pressed={wheel === w} onclick={() => (wheel = w)}>{t(`editor.raw.wheel.${w}`)}</button>
        {/each}
      </div>
      <AdjustKnob knob={knobs.get(`${wheel}Hue`)!} label={t('editor.raw.p.gradeHue')} {...shared} />
      <AdjustKnob knob={knobs.get(`${wheel}Sat`)!} label={t('editor.raw.p.gradeSat')} {...shared} />
      <AdjustKnob knob={knobs.get(`${wheel}Lum`)!} label={t('editor.raw.p.gradeLum')} {...shared} />
      <AdjustKnob knob={knobs.get('gradeBlend')!} label={t('editor.raw.p.gradeBlend')} {...shared} />
      <AdjustKnob knob={knobs.get('gradeBalance')!} label={t('editor.raw.p.gradeBalance')} {...shared} />
    {:else}
      {#each knobsOf(id).filter((k) => rawKnobVisible(k, values)) as k (k.key)}
        <div class:sub={!!k.parent}><AdjustKnob knob={k} {...shared} /></div>
      {/each}
    {/if}
  {/snippet}
</AdjustPanel>

<style>
  .tabs {
    display: flex;
    gap: 4px;
  }

  .tabs .btn {
    flex: 1 1 auto;
    min-width: 0;
    padding: 0 6px;
  }

  .name {
    color: var(--text-1);
    font-size: var(--fs-xs, 11px);
  }

  .sub {
    padding-left: 10px;
    border-left: 1px solid var(--border-1);
  }

  .white {
    display: grid;
    grid-template-columns: auto 1fr auto;
    align-items: center;
    gap: 6px;
    margin-bottom: 3px;
  }

  .pick {
    display: grid;
    place-items: center;
    width: 26px;
    padding: 0;
  }
</style>

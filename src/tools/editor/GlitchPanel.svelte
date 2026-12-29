<!--
  Filter > Glitchery: a picture as a damaged file (core/glitchery.ts), in the
  panel it shares with Camera Raw (AdjustPanel.svelte).
-->
<script lang="ts">
  import Dropdown from '../../lib/components/Dropdown.svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import AdjustKnob from './AdjustKnob.svelte'
  import AdjustPanel from './AdjustPanel.svelte'
  import { GLITCH_PRESET_IDS, GLITCH_SECTIONS, glitchKnobVisible, glitchPreset, glitchPresetOf, glitchSize, glitchSurprise, newSeed, SEED, type GlitchPreset } from './core/glitchery'
  import type { Histogram, Knob, KnobValues } from './core/paneleffect'

  interface Props {
    values: KnobValues
    /** Of the picture, in pixels. */
    width: number
    height: number
    off: ReadonlySet<string>
    histogram: Histogram | null
    before: boolean
    canApply: boolean
    onSet: (key: string, value: number) => void
    /** Several at once, one step of undo. */
    onSetMany: (values: KnobValues) => void
    onSettle: () => void
    onToggle: (section: string) => void
    onBefore: (hold: boolean) => void
    onReset: () => void
    onCancel: () => void
    onApply: () => void
  }

  let { values, width, height, off, histogram, before, canApply, onSet, onSetMany, onSettle, onToggle, onBefore, onReset, onCancel, onApply }: Props = $props()

  const knobsOf = (id: string): Knob[] => GLITCH_SECTIONS.find((s) => s.id === id)!.knobs
  const shared = $derived({ values, names: 'editor.glitch', onSet, onSettle })
  const preset = $derived(glitchPresetOf(values))

  // The slider of the resolution goes by doublings: 300 px of a 6000 px
  // picture is not squeezed into its first millimetre.
  const LEAST = 8
  const long = $derived(Math.max(width, height))
  const side = $derived(values.resolution! > 0 ? Math.min(values.resolution!, long) : long)
  const size = $derived(glitchSize(values, width, height))
  function setSide(px: number): void {
    const n = Math.max(LEAST, Math.round(px))
    onSet('resolution', n >= long ? 0 : n)
  }
  function typedSide(input: HTMLInputElement): void {
    if (Number(input.value) > 0) {
      setSide(Number(input.value))
      onSettle()
    }
    input.value = String(side)
  }
</script>

<AdjustPanel title={t('editor.glitch.title')} names="editor.glitch" sections={GLITCH_SECTIONS} folded={['quant', 'mosh', 'tear', 'sort', 'color', 'bytes', 'signal', 'output']} {off} {histogram} {before} {canApply} {onToggle} {onBefore} {onReset} {onCancel} {onApply}>
  {#snippet tools()}
    <button class="btn small" title={t('editor.glitch.surpriseTip')} onclick={() => onSetMany(glitchSurprise())}>{t('editor.glitch.surprise')}</button>
  {/snippet}
  {#snippet extra()}
    <div class="row">
      <span class="name">{t('editor.glitch.preset')}</span>
      <Dropdown
        value={preset ?? 'custom'}
        label={t('editor.glitch.preset')}
        options={[...(preset ? [] : [{ value: 'custom', label: t('editor.raw.custom') }]), ...GLITCH_PRESET_IDS.map((id) => ({ value: id as string, label: t(`editor.glitch.preset.${id}`) }))]}
        onChange={(id) => id !== 'custom' && onSetMany(glitchPreset(id as GlitchPreset, values.seed!))}
      />
    </div>
    <div class="seed">
      <AdjustKnob knob={SEED} {...shared} />
      <button class="btn small" title={t('editor.glitch.rerollTip')} onclick={() => onSetMany({ seed: newSeed() })}>{t('editor.glitch.reroll')}</button>
    </div>
  {/snippet}
  {#snippet body(id)}
    {#each knobsOf(id).filter((k) => glitchKnobVisible(k, values)) as k (k.key)}
      {#if k.key === 'resolution'}
        <label class="side-knob">
          <span class="name">{t('editor.glitch.p.resolution')}</span>
          <input class="value field" type="number" min={LEAST} max={long} value={side} onchange={(e) => typedSide(e.currentTarget)} />
          <input
            class="bar"
            type="range"
            min={Math.min(Math.log2(LEAST), Math.log2(long))}
            max={Math.log2(long)}
            step="any"
            value={Math.log2(side)}
            title={t('editor.raw.resetKnob')}
            oninput={(e) => setSide(2 ** Number(e.currentTarget.value))}
            onchange={onSettle}
            ondblclick={() => {
              onSet('resolution', 0)
              onSettle()
            }}
          />
        </label>
        <p class="size">{size[0]} × {size[1]} px</p>
      {:else}
        <div class:sub={!!k.parent}><AdjustKnob knob={k} {...shared} /></div>
      {/if}
    {/each}
  {/snippet}
</AdjustPanel>

<style>
  .row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 2fr);
    align-items: center;
    gap: 8px;
  }

  .seed {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: end;
    gap: 8px;
  }

  .name,
  .size {
    color: var(--text-1);
    font-size: var(--fs-xs, 11px);
  }

  .size {
    margin: 0;
  }

  .side-knob {
    display: grid;
    grid-template-columns: 1fr 58px;
    align-items: center;
    gap: 1px 8px;
  }

  .value {
    width: 100%;
    height: 20px;
    padding: 0 4px;
    text-align: right;
  }

  .bar {
    grid-column: 1 / -1;
    width: 100%;
  }

  .sub {
    padding-left: 10px;
    border-left: 1px solid var(--border-1);
  }
</style>

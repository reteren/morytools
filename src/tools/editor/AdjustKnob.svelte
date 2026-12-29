<!-- One setting of Camera Raw or Glitchery: a slider with its number, a list or a colour. A double click puts it back. -->
<script lang="ts">
  import { onDestroy } from 'svelte'
  import ColorButton from '../../lib/components/ColorButton.svelte'
  import Dropdown from '../../lib/components/Dropdown.svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import type { Knob, KnobValues } from './core/paneleffect'

  interface Props {
    knob: Knob
    values: KnobValues
    /** Where the names are: `<names>.p.<key>`, `<names>.<key>.<option>`. */
    names: string
    label?: string
    track?: string
    onSet: (key: string, value: number) => void
    onSettle: () => void
  }

  let { knob: k, values, names, label: given, track: painted, onSet, onSettle }: Props = $props()
  const label = $derived(given ?? t(`${names}.p.${k.key}`))
  const track = $derived(painted ?? k.track)

  // A colour changes all the while its picker is open: one step for the lot.
  let settleTimer = 0
  onDestroy(() => clearTimeout(settleTimer))
  function settleSoon(): void {
    clearTimeout(settleTimer)
    settleTimer = window.setTimeout(onSettle, 400)
  }

  const hex = (color: number): string => `#${color.toString(16).padStart(6, '0')}`
  const int = (text: string): number => (/^#[0-9a-f]{6}$/i.test(text) ? parseInt(text.slice(1), 16) : 0)
  const option = (o: string): string => (/^\d+$/.test(o) ? `${o} px` : t(`${k.optionNames ?? `${names}.${k.key}`}.${o}`))

  function typed(input: HTMLInputElement): void {
    const v = Number(input.value)
    if (input.value !== '' && Number.isFinite(v)) {
      const inside = Math.min(k.max, Math.max(k.min, v))
      // Whole numbers stay whole: some of them are places in a list.
      onSet(k.key, Number.isInteger(k.step) ? Math.round(inside) : inside)
      onSettle()
    }
    input.value = String(values[k.key])
  }
</script>

{#if k.options}
  <div class="choice">
    <span class="name">{label}</span>
    <Dropdown
      value={String(values[k.key])}
      {label}
      options={k.options.map((o, i) => ({ value: String(i), label: option(o) }))}
      onChange={(v) => {
        onSet(k.key, Number(v))
        onSettle()
      }}
    />
  </div>
{:else if k.color}
  <div class="choice">
    <span class="name">{label}</span>
    <ColorButton
      value={hex(values[k.key]!)}
      {label}
      showLabel={false}
      onChange={(color) => {
        onSet(k.key, int(color))
        settleSoon()
      }}
    />
  </div>
{:else}
  <label class="knob">
    <span class="name">{label}</span>
    <input class="value field" type="number" min={k.min} max={k.max} step={k.step} value={values[k.key]} onchange={(e) => typed(e.currentTarget)} />
    <input
      class="bar"
      class:painted={!!track}
      style:--track={track}
      type="range"
      min={k.min}
      max={k.max}
      step={k.step}
      value={values[k.key]}
      title={t('editor.raw.resetKnob')}
      oninput={(e) => onSet(k.key, Number(e.currentTarget.value))}
      onchange={onSettle}
      ondblclick={() => {
        onSet(k.key, k.value)
        onSettle()
      }}
    />
  </label>
{/if}

<style>
  .knob {
    display: grid;
    grid-template-columns: 1fr 58px;
    align-items: center;
    gap: 1px 8px;
  }

  .name {
    color: var(--text-1);
    font-size: var(--fs-xs, 11px);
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

  .bar.painted::-webkit-slider-runnable-track {
    height: 6px;
    background: var(--track);
  }

  .bar.painted::-webkit-slider-thumb {
    margin-top: -5px;
  }

  .choice {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1.4fr);
    align-items: center;
    gap: 8px;
  }
</style>

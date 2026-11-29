<!--
  Filter > Camera Raw: the develop sliders in folding sections, with a
  histogram on top. Each section has an eye that switches it off; a double
  click on a slider puts it back to its default.
-->
<script lang="ts">
  import Dropdown from '../../lib/components/Dropdown.svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import { RAW_BAND_COLORS, RAW_BANDS, RAW_SECTIONS, RAW_WHEELS, type RawKnob, type RawSectionId, type RawValues } from './core/cameraraw'

  interface Props {
    values: RawValues
    off: ReadonlySet<RawSectionId>
    histogram: [Uint32Array, Uint32Array, Uint32Array] | null
    picking: boolean
    before: boolean
    canApply: boolean
    onSet: (key: string, value: number) => void
    onSettle: () => void
    onToggle: (section: RawSectionId) => void
    onAuto: () => void
    onWhite: (mode: 'asShot' | 'auto') => void
    onPick: () => void
    onBefore: (hold: boolean) => void
    onReset: () => void
    onCancel: () => void
    onApply: () => void
  }

  let { values, off, histogram, picking, before, canApply, onSet, onSettle, onToggle, onAuto, onWhite, onPick, onBefore, onReset, onCancel, onApply }: Props = $props()

  let closed = $state<Record<string, boolean>>({ curve: true, mixer: true, grading: true, detail: true })
  let mixerTab = $state<'hue' | 'sat' | 'lum'>('hue')
  let wheel = $state<(typeof RAW_WHEELS)[number]>('sh')
  let graph = $state<HTMLCanvasElement | null>(null)

  const knobs = new Map(RAW_SECTIONS.flatMap((s) => s.knobs).map((k) => [k.key, k]))
  const whiteMode = $derived(values.temperature === 0 && values.tint === 0 ? 'asShot' : 'custom')

  function visible(k: RawKnob): boolean {
    if (!k.parent) return true
    const parent = knobs.get(k.parent)!
    return values[parent.key] !== parent.value
  }

  function typed(k: RawKnob, text: string): void {
    const v = Number(text)
    if (Number.isFinite(v)) {
      onSet(k.key, Math.min(k.max, Math.max(k.min, v)))
      onSettle()
    }
  }

  $effect(() => {
    const c = graph
    if (!c) return
    const g = c.getContext('2d')!
    g.clearRect(0, 0, c.width, c.height)
    if (!histogram) return
    let top = 1
    for (const h of histogram) for (let i = 2; i < 254; i++) top = Math.max(top, h[i]!)
    g.globalCompositeOperation = 'lighter'
    ;['#d8473f', '#46b455', '#4a78e0'].forEach((color, ch) => {
      g.fillStyle = color
      g.beginPath()
      g.moveTo(0, c.height)
      for (let i = 0; i < 256; i++) {
        const y = Math.sqrt(Math.min(1, histogram[ch]![i]! / top)) * (c.height - 2)
        g.lineTo((i / 255) * c.width, c.height - y)
      }
      g.lineTo(c.width, c.height)
      g.closePath()
      g.fill()
    })
    g.globalCompositeOperation = 'source-over'
  })
</script>

{#snippet slider(k: RawKnob, label: string, track?: string)}
  <label class="knob">
    <span class="name">{label}</span>
    <input
      class="value field"
      type="number"
      min={k.min}
      max={k.max}
      step={k.step}
      value={values[k.key]}
      onchange={(e) => typed(k, e.currentTarget.value)}
    />
    <input
      class="bar"
      class:painted={!!(track ?? k.track)}
      style:--track={track ?? k.track}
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
{/snippet}

{#snippet head(id: RawSectionId)}
  <div class="head">
    <button class="fold" aria-expanded={!closed[id]} onclick={() => (closed[id] = !closed[id])}>
      <span class="arrow" class:open={!closed[id]} aria-hidden="true"></span>
      {t(`editor.raw.section.${id}`)}
    </button>
    <button class="eye" class:off={off.has(id)} aria-pressed={!off.has(id)} title={t('editor.raw.sectionToggle')} aria-label={t('editor.raw.sectionToggle')} onclick={() => onToggle(id)}>
      <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true"><path d="M1 8s2.6-4.5 7-4.5S15 8 15 8s-2.6 4.5-7 4.5S1 8 1 8Z" fill="none" stroke="currentColor" /><circle cx="8" cy="8" r="2" fill="currentColor" /></svg>
    </button>
  </div>
{/snippet}

<div class="raw">
  <div class="top">
    <h3 class="stamp">{t('editor.raw.title')}</h3>
    <canvas class="histogram" bind:this={graph} width="300" height="72" aria-label={t('editor.raw.histogram')}></canvas>
    <div class="tools">
      <button class="btn small" title={t('editor.raw.autoTip')} onclick={onAuto}>{t('editor.raw.auto')}</button>
      <button class="btn small" title={t('editor.raw.resetTip')} onclick={onReset}>{t('editor.raw.reset')}</button>
      <button
        class="btn small"
        aria-pressed={before}
        title={t('editor.raw.beforeTip')}
        onpointerdown={() => onBefore(true)}
        onpointerup={() => onBefore(false)}
        onpointerleave={() => before && onBefore(false)}
      >{t('editor.raw.before')}</button>
    </div>
  </div>

  <div class="scroll">
    {#each RAW_SECTIONS as s (s.id)}
      <section class:dim={off.has(s.id)}>
        {@render head(s.id)}
        {#if !closed[s.id]}
          <div class="body">
            {#if s.id === 'color'}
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
            {#if s.id === 'mixer'}
              <div class="tabs" role="group">
                {#each ['hue', 'sat', 'lum'] as const as tab (tab)}
                  <button class="btn small" aria-pressed={mixerTab === tab} onclick={() => (mixerTab = tab)}>{t(`editor.raw.mixer.${tab}`)}</button>
                {/each}
              </div>
              {#each RAW_BANDS as band, i (band)}
                {@render slider(knobs.get(`${mixerTab}${i}`)!, t(`editor.raw.band.${band}`), `linear-gradient(to right, #6e6e70, ${RAW_BAND_COLORS[i]})`)}
              {/each}
            {:else if s.id === 'grading'}
              <div class="tabs" role="group">
                {#each RAW_WHEELS as w (w)}
                  <button class="btn small" aria-pressed={wheel === w} onclick={() => (wheel = w)}>{t(`editor.raw.wheel.${w}`)}</button>
                {/each}
              </div>
              {@render slider(knobs.get(`${wheel}Hue`)!, t('editor.raw.p.gradeHue'))}
              {@render slider(knobs.get(`${wheel}Sat`)!, t('editor.raw.p.gradeSat'))}
              {@render slider(knobs.get(`${wheel}Lum`)!, t('editor.raw.p.gradeLum'))}
              {@render slider(knobs.get('gradeBlend')!, t('editor.raw.p.gradeBlend'))}
              {@render slider(knobs.get('gradeBalance')!, t('editor.raw.p.gradeBalance'))}
            {:else}
              {#each s.knobs.filter(visible) as k (k.key)}
                <div class:sub={!!k.parent}>{@render slider(k, t(`editor.raw.p.${k.key}`))}</div>
              {/each}
            {/if}
          </div>
        {/if}
      </section>
    {/each}
  </div>

  <div class="actions">
    <button class="btn" onclick={onCancel}>{t('action.cancel')}</button>
    <button class="btn primary" disabled={!canApply} onclick={onApply}>{t('editor.apply')}</button>
  </div>
</div>

<style>
  .raw {
    display: flex;
    flex-direction: column;
    flex: 1;
    gap: 8px;
    min-height: 0;
  }

  .top {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .histogram {
    width: 100%;
    height: 72px;
    display: block;
    background: var(--steel-0);
    border: 1px solid var(--border-1);
  }

  .tools,
  .tabs {
    display: flex;
    gap: 4px;
  }

  .tools .btn,
  .tabs .btn {
    flex: 1 1 auto;
    min-width: 0;
    padding: 0 6px;
  }

  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    margin-right: -6px;
    padding-right: 6px;
  }

  section {
    border-top: 1px solid var(--border-1);
  }

  section.dim .body {
    opacity: 0.45;
  }

  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .fold {
    display: flex;
    flex: 1;
    align-items: center;
    gap: 7px;
    padding: 7px 0;
    border: 0;
    background: none;
    color: var(--text-bright);
    font: inherit;
    font-weight: 600;
    text-align: left;
    cursor: pointer;
  }

  .arrow {
    width: 0;
    height: 0;
    border-top: 4px solid transparent;
    border-bottom: 4px solid transparent;
    border-left: 5px solid currentColor;
    transition: transform 0.12s ease-out;
  }

  .arrow.open {
    transform: rotate(90deg);
  }

  .eye {
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    border: 0;
    background: none;
    color: var(--text-2);
    cursor: pointer;
  }

  .eye:hover {
    color: var(--text-bright);
  }

  .eye.off {
    color: var(--text-3);
    opacity: 0.5;
  }

  .body {
    display: flex;
    flex-direction: column;
    gap: 5px;
    padding-bottom: 10px;
  }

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

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 6px;
  }

  @media (prefers-reduced-motion: reduce) {
    .arrow {
      transition: none;
    }
  }
</style>

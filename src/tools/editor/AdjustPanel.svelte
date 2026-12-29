<!--
  The panel that takes the Editor's right column while Camera Raw or Glitchery
  is open: a histogram and the main keys on top, folding sections with an eye
  that switches each one off, Cancel and Apply below.
-->
<script lang="ts">
  import type { Snippet } from 'svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import { rustField } from '../../lib/rustField'
  import type { Histogram, KnobSection } from './core/paneleffect'

  interface Props {
    title: string
    /** Where the section names are: `<names>.section.<id>`. */
    names: string
    sections: readonly KnobSection[]
    /** Folded when the panel opens. */
    folded: readonly string[]
    off: ReadonlySet<string>
    histogram: Histogram | null
    before: boolean
    canApply: boolean
    /** The keys before Reset and Before. */
    tools: Snippet
    /** A row under the keys. */
    extra?: Snippet
    body: Snippet<[string]>
    onToggle: (section: string) => void
    onBefore: (hold: boolean) => void
    onReset: () => void
    onCancel: () => void
    onApply: () => void
  }

  let { title, names, sections, folded, off, histogram, before, canApply, tools, extra, body, onToggle, onBefore, onReset, onCancel, onApply }: Props = $props()

  // svelte-ignore state_referenced_locally
  let closed = $state<Record<string, boolean>>(Object.fromEntries(folded.map((id) => [id, true])))
  let graph = $state<HTMLCanvasElement | null>(null)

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

{#snippet head(id: string)}
  <div class="head">
    <button class="fold" aria-expanded={!closed[id]} onclick={() => (closed[id] = !closed[id])}>
      <span class="arrow" class:open={!closed[id]} aria-hidden="true"></span>
      {t(`${names}.section.${id}`)}
    </button>
    <button class="eye" class:off={off.has(id)} aria-pressed={!off.has(id)} title={t('editor.raw.sectionToggle')} aria-label={t('editor.raw.sectionToggle')} onclick={() => onToggle(id)}>
      <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true"><path d="M1 8s2.6-4.5 7-4.5S15 8 15 8s-2.6 4.5-7 4.5S1 8 1 8Z" fill="none" stroke="currentColor" /><circle cx="8" cy="8" r="2" fill="currentColor" /></svg>
    </button>
  </div>
{/snippet}

<div class="raw">
  <div class="top">
    <h3 class="stamp">{title}</h3>
    <canvas class="histogram" bind:this={graph} width="300" height="72" aria-label={t('editor.raw.histogram')}></canvas>
    <div class="tools">
      {@render tools()}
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
    {@render extra?.()}
  </div>

  <div class="scroll">
    <div class="sheet">
    <!-- Painted once, taller than the sections get, and cut to them. -->
    <div class="rust" aria-hidden="true"><div class="rust-sheet" use:rustField={{ seed: 5511, stains: 1, floor: 0.12, drips: 0.1, blend: true, smooth: 2 }}></div></div>
    {#each sections as s (s.id)}
      <section class:dim={off.has(s.id)}>
        {@render head(s.id)}
        {#if !closed[s.id]}
          <div class="body">{@render body(s.id)}</div>
        {/if}
      </section>
    {/each}
    </div>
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

  .tools {
    display: flex;
    gap: 4px;
  }

  .tools :global(.btn) {
    flex: 1 1 auto;
    min-width: 0;
    padding: 0 6px;
  }

  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    margin: 0 -6px;
    border: solid var(--border-1);
    border-width: 1px 0;
  }

  /* The steel and its rust belong to the sheet the sliders are on and scroll
     with it, as on every plate (2.2.8: they must not ride along with the view). */
  .sheet {
    position: relative;
    isolation: isolate;
    min-height: 100%;
    padding: 0 6px;
    background: var(--tx-plate) 0 0 / 256px 256px var(--steel-3);
  }

  .rust {
    position: absolute;
    inset: 0;
    z-index: -1;
    overflow: hidden;
    pointer-events: none;
  }

  .rust-sheet {
    position: absolute;
    inset: 0 0 auto;
    height: 3200px;
  }

  .sheet > section:first-of-type {
    border-top: 0;
  }

  :global(:root[data-design='simple']) .sheet {
    background: none;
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

  /* White on a light theme's panel is no text at all. */
  :global(:root[data-design='simple']) .fold {
    color: var(--text-1);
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

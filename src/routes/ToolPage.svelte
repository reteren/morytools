<!--
  Frame around every tool: title bar with Back and the tool body. A tool that
  is not built yet shows its roadmap phase. To add a tool UI: create
  src/tools/<id>/<Name>Tool.svelte and add it to src/lib/tools/loaders.ts.
-->
<script lang="ts">
  import Icon from '../lib/components/Icon.svelte'
  import ToolTabs from '../lib/components/ToolTabs.svelte'
  import { rustStyle, seedOf } from '../lib/rust'
  import { rustField } from '../lib/rustField'
  import { t } from '../lib/i18n/index.svelte'
  import { navigate, toolInfo } from '../lib/stores/app.svelte'
  import { TOOL_META } from '../lib/tools/registry'
  import type { ToolId } from '../lib/types'
  import { toolComponent } from '../lib/tools/loaders'
  import Planned from './Planned.svelte'

  let { tool }: { tool: ToolId } = $props()
  const status = $derived(toolInfo(tool)?.status ?? 'planned')
  // Loaded on first open (or already by the idle preload): src/lib/tools/loaders.ts.
  const ui = $derived(toolComponent(tool))
</script>

<div class="page">
  <!-- Rust grows from the controls and the corners (2.5.6, src/lib/rustField.ts). -->
  <header
    class="plate"
    use:rustField={{
      seed: seedOf(`head-${tool}`),
      targets: '.back, .display, .badge .led, .tab, .vent',
      clean: '.badge .stamp',
      edges: [0.65, 0.95, 1, 0.95],
      edgeReach: 8,
      reach: 10,
      stains: 0.7,
      // The Editor's header is painted as the plate frames (2.6.6, author).
      blend: tool === 'editor',
      // ...and its rust fades into the iron round the vent, no hard rim
      // (2.7.9, author: "near the holes the rust breaks off too sharply").
      soft: tool === 'editor' ? 0.7 : 0,
      smooth: tool === 'editor' ? 4 : 0,
    }}
  >
    <!-- In the Editor a yellow lamp like its other keys (2.6.8, author). -->
    <button class={tool === 'editor' ? 'led-key wide back' : 'btn back'} onclick={() => navigate({ name: 'home' })} title="Esc">
      <span class="arrow" aria-hidden="true"></span>{t('nav.home')}
    </button>
    <span class="display well">
      <span class="glyph"><Icon d={TOOL_META[tool].icon} size={16} /></span>
      <span class="title">{t(`tool.${tool}.name`)}</span>
    </span>
    {#if status === 'preview'}
      <span class="badge"><span class="led on" aria-hidden="true"></span><span class="stamp">{t('badge.preview')}</span></span>
    {/if}
    <!-- Every open tool is a tab (D-070). -->
    <ToolTabs current={tool} />
    <span class="vent" aria-hidden="true"></span>
  </header>
  <div class="beam-h"></div>

  <div class="body" style={rustStyle(seedOf(tool), 2)}>
    {#if ui}
      {#await ui then Tool}
        <Tool />
      {/await}
    {:else}
      <Planned {tool} />
    {/if}
  </div>
</div>

<style>
  .page {
    display: grid;
    grid-template-rows: auto auto 1fr;
    /* The window's width, not the tabs' (D-070): a long tab strip scrolls inside the header. */
    grid-template-columns: minmax(0, 1fr);
    height: 100%;
  }

  header {
    display: flex;
    align-items: center;
    gap: 12px;
    height: 44px;
    padding: 0 10px;
    box-shadow: none;
  }

  .back {
    gap: 8px;
  }

  .back.led-key {
    display: inline-flex;
    align-items: center;
    height: 28px;
    padding: 0 12px 0 14px;
    font-weight: 700;
    font-size: var(--fs-sm);
  }

  .back.led-key .arrow {
    border-inline-end-color: currentColor;
    filter: drop-shadow(0 1px 0 rgb(255 250 210 / 0.6));
  }

  /* Held down, the label sinks a pixel with the lamp. */
  .back.led-key:active {
    padding: 1px 11px 0 15px;
  }

  /* A small pressed triangle instead of a text arrow. */
  .arrow {
    width: 0;
    height: 0;
    border-block: 4px solid transparent;
    border-inline-end: 6px solid var(--ink-plate);
    filter: drop-shadow(0 1px 0 var(--ink-emboss));
  }

  .display {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    height: 28px;
    min-width: 220px;
    padding: 0 12px 0 8px;
  }

  .glyph {
    animation: backlight var(--dur-slow) steps(4);
    display: inline-grid;
    color: var(--hazard);
  }

  /* On open the readout is printed onto the display left to right, one
     cell at a time, and the glyph's backlight flickers on. */
  .title {
    animation: readout 200ms steps(10, end);
    font-weight: 700;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    font-size: var(--fs-sm);
  }

  @keyframes backlight {
    0% {
      opacity: 0.2;
    }
    40% {
      opacity: 1;
    }
    60% {
      opacity: 0.5;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .title,
    .glyph {
      animation: none;
    }
  }

  .badge {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .badge .stamp {
    font-size: var(--fs-2xs);
  }

  .vent {
    flex: 1;
    align-self: center;
    height: 16px;
    max-width: 180px;
    margin-inline-start: auto;
    opacity: 0.85;
  }

  .body {
    min-height: 0;
  }
</style>

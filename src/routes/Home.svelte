<!--
  The tool grid (answer 18: grid first, iloveimg-style), as a rack of bolted
  modules. Files dropped here light up the tools that accept them; clicking a
  module opens it with them.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import ToolCard from '../lib/components/ToolCard.svelte'
  import { rustStyle, seedOf } from '../lib/rust'
  import { t } from '../lib/i18n/index.svelte'
  import { app, onFiles, openTool, toolInfo } from '../lib/stores/app.svelte'
  import { TOOL_ORDER, accepts } from '../lib/tools/registry'
  import type { ToolId } from '../lib/types'

  onMount(() => onFiles((files) => (app.pending = [...app.pending, ...files])))

  const kinds = $derived(new Set(app.pending.map((f) => f.kind)))

  function fits(id: ToolId): boolean {
    for (const k of kinds) if (!accepts(id, k)) return false
    return true
  }

  function open(id: ToolId): void {
    const files = app.pending.filter((f) => accepts(id, f.kind))
    openTool(id, files)
  }
</script>

<section class="home">
  <header class="plate rusted" style={rustStyle(seedOf('home'))}>
    <div class="brand">
      <h1 class="stamp">{t('app.name')}</h1>
    </div>
    <div class="display well">
      {#if app.pending.length > 0}
        <span class="led on" aria-hidden="true"></span>
        <span class="line">{t('home.pending', { count: app.pending.length })}</span>
        <button class="btn" onclick={() => (app.pending = [])}>{t('home.pendingClear')}</button>
      {:else}
        <span class="led" aria-hidden="true"></span>
        <span class="line marquee"><span>{t('app.tagline')} &nbsp;·&nbsp; {t('home.dropHint')}</span></span>
      {/if}
    </div>
  </header>

  <div class="beam-h"></div>

  <div class="rack plate rusted" style={rustStyle(seedOf('rack'))}>
    <div class="grid">
      {#each TOOL_ORDER as id, i (id)}
        <ToolCard
          {id}
          index={i}
          info={toolInfo(id)}
          highlighted={app.pending.length > 0 && fits(id)}
          dimmed={app.pending.length > 0 && !fits(id)}
          onopen={open}
        />
      {/each}
    </div>
  </div>
</section>

<style>
  .home {
    display: flex;
    flex-direction: column;
    height: 100%;
  }

  header {
    display: flex;
    align-items: stretch;
    gap: 16px;
    padding: 14px 18px;
    box-shadow: none;
  }

  .brand {
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 6px;
  }

  /* The name on the home header only, in the author's chosen face. */
  @font-face {
    font-family: 'Roman Grid Caps';
    src: url('../assets/fonts/RomanGridCaps.ttf') format('truetype');
    font-display: block;
  }

  h1 {
    margin: 0;
    font-family: 'Roman Grid Caps', var(--font-stamp);
    font-weight: 400;
    font-size: 26px;
    letter-spacing: 0.16em;
    line-height: 1;
  }

  .display {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 10px;
    min-height: 40px;
  }

  .line {
    flex: 1;
    min-width: 0;
    font-size: var(--fs-md);
    letter-spacing: 0.04em;
    white-space: nowrap;
    overflow: hidden;
  }

  /* The scrolling title of a 2000s player display. */
  .marquee span {
    display: inline-block;
    padding-left: 100%;
    animation: marquee 22s linear infinite;
  }

  @keyframes marquee {
    to {
      transform: translateX(-100%);
    }
  }

  /* The cabinet the modules are bolted onto: one big rusted plate, the same
     material as Settings (trial, the author may go back to the tread recess). */
  .rack {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 24px 20px 20px;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(232px, 1fr));
    gap: 16px;
  }
</style>

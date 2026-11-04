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

  <div class="rack plate rusted" style={rustStyle(seedOf('rack'), 2)}>
    <div class="bay" aria-hidden="true"><div class="door"></div></div>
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

  h1 {
    margin: 0;
    font-size: 22px;
    letter-spacing: 0.22em;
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

  /* The cabinet the modules are bolted onto: steel eaten by rust over most of
     its face, as the reference's panels (2.0.2). The cards stay steel, so only
     they, their text and their buttons are clean. */
  .rack {
    isolation: isolate;
  }

  .grid {
    position: relative;
    z-index: 1;
  }

  /* A garage door over the rack (2.2.5, author): whenever the home screen
     appears (start, back from a tool or from settings) it gives a short tug
     down, as if pulled by its handle, and rolls up fast, out through the top
     of the rack, which clips it. It replaces the cards bolting on one by one
     from the top left. pointer-events: none, so a click is never lost to it.
     Texture: tools/gen_textures.py garage_door, the rack's size (fixed window). */
  /* The door runs in its own bay, which clips it (2.2.6). Clipped by the rack
     itself, its tug down and its shadow poked 2 px past the rack's bottom for
     a frame: the rack (overflow: auto) grew a scrollbar, lost 14 px of width
     and everything jumped left and back (author: "a half-frame jump left"). */
  .bay {
    position: absolute;
    inset: 0;
    z-index: 2;
    overflow: hidden;
    pointer-events: none;
  }

  .door {
    position: absolute;
    inset: 0;
    background: var(--tx-garage-door) 0 0 / 100% 100% no-repeat var(--steel-3);
    box-shadow: 0 6px 0 color-mix(in srgb, var(--steel-0) 55%, transparent);
    pointer-events: none;
    animation: door-up 480ms cubic-bezier(0.42, 0, 0.9, 0.6) 40ms forwards;
  }

  @keyframes door-up {
    0% {
      transform: translateY(0);
    }
    14% {
      transform: translateY(3px);
    }
    100% {
      transform: translateY(calc(-100% - 8px));
      visibility: hidden;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .bay {
      display: none;
    }
  }

  :global(.reduced-motion) .bay {
    display: none;
  }

  /* The window has a fixed size (2.2.2), so the rack is one baked picture:
     iron, its rust patches, rust gathered round every button and in from the
     frame, painted as one field (tools/gen_textures.py home_rack, layout from
     tools/home-layout.json). No nine-slice halos: they stopped in straight
     lines and stepped where they met (author). */
  .rack.rusted {
    background:
      var(--tx-rack-home) 0 0 / 100% 100% no-repeat,
      var(--steel-3);
    /* The rust is darkest where the plate meets the girders and lightens
       towards the middle: it creeps in from the frame. */
    box-shadow:
      inset 0 0 0 1px var(--steel-0),
      /* Brown-grey, not the dark-crust maroon: a saturated wash read as a
         hard brush stroke (author, 2.1.2). */
      inset 0 0 90px 18px color-mix(in srgb, color-mix(in srgb, var(--rust-0) 45%, var(--steel-1)) 70%, transparent);
  }

  /* The rust is painted for a 1116×672 rack (D-050): in a bigger window
     (D-058) the rack keeps that size and sits in the middle of the free
     space, which is plain iron. At the minimum window size it fills it. */
  .rack {
    flex: none;
    box-sizing: border-box;
    width: 1116px;
    height: 672px;
    margin: auto;
    overflow: auto;
    padding: 24px 20px 14px;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(232px, 1fr));
    gap: 16px;
  }
</style>

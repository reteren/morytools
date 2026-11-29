<!--
  The tool grid (answer 18: grid first, iloveimg-style), as a rack of bolted
  modules. Files dropped here light up the tools that accept them; clicking a
  module opens it with them.
-->
<script lang="ts">
  import { onMount, untrack } from 'svelte'
  import ToolCard from '../lib/components/ToolCard.svelte'
  import ToolTabs from '../lib/components/ToolTabs.svelte'
  import { rustStyle, seedOf } from '../lib/rust'
  import { rustField, type RustOptions } from '../lib/rustField'
  import { t } from '../lib/i18n/index.svelte'
  import { app, onFiles, openTool, toolInfo } from '../lib/stores/app.svelte'
  import { TOOL_ORDER, accepts } from '../lib/tools/registry'
  import type { ToolId } from '../lib/types'

  // The tab bay (2.8.9, author): a light, sparse rust on the frame, one
  // pattern; inside, a thick, sharp, darker rust that creeps in from the
  // channel's walls and corners and thins out towards the middle, as round
  // the cards on the rack.
  const BAY_RUST: RustOptions = { seed: 8101, edges: [0.6, 0.55, 0.65, 0.55], edgeReach: 4, stains: 0.5, blend: true }
  const CHANNEL_RUST: RustOptions = { seed: 8102, edges: [0.55, 1, 0.6, 1], edgeReach: 4, cornerReach: 46, stains: 0.6, drips: 0.015 }

  onMount(() => onFiles((files) => (app.pending = [...app.pending, ...files])))

  const kinds = $derived(new Set(app.pending.map((f) => f.kind)))

  function fits(id: ToolId): boolean {
    for (const k of kinds) if (!accepts(id, k)) return false
    return true
  }

  // The rack is laid out for the minimum window (RACK_W × RACK_H) and grows
  // with the window as one piece, keeping its proportions (2.5.5, author).
  const RACK_W = 1116
  const RACK_H = 672
  let yard: HTMLDivElement | undefined = $state()
  let grid: HTMLDivElement | undefined = $state()
  let scale = $state(1)
  /** Longer descriptions make taller rows: the gaps close up before the last row is cut. */
  let tight = $state(false)
  const GAP = 16
  const TIGHT_GAP = 10
  const TOP = 24

  $effect(() => {
    if (!yard || !grid) return
    const el = yard
    const cards = grid
    const fit = (): void => {
      const s = Math.min(el.clientWidth / RACK_W, el.clientHeight / RACK_H)
      scale = Math.max(1, Math.floor(s * 1000) / 1000)
      // The rows as they stand with full gaps, against what the window shows of the rack.
      const rows = getComputedStyle(cards).gridTemplateRows.split(' ').length
      const full = cards.offsetHeight + (untrack(() => tight) ? (rows - 1) * (GAP - TIGHT_GAP) : 0)
      tight = TOP + full + 6 > Math.min(RACK_H, el.clientHeight / scale)
    }
    const ro = new ResizeObserver(fit)
    ro.observe(el)
    ro.observe(cards)
    fit()
    return () => ro.disconnect()
  })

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
    <!-- The open tools' tabs in place of the old marquee (D-070, author), in a
         bolted bay in the middle of the header (2.8.8, author: "a frame, so
         they do not just lie on the metal"). -->
    <div class="tab-bay" use:rustField={BAY_RUST}>
      <span class="rivet tl" aria-hidden="true"></span>
      <span class="rivet tr" aria-hidden="true"></span>
      <span class="rivet bl" aria-hidden="true"></span>
      <span class="rivet br" aria-hidden="true"></span>
      <div class="channel" use:rustField={CHANNEL_RUST}><ToolTabs /></div>
    </div>
    {#if app.pending.length > 0}
      <div class="display well">
        <span class="led on" aria-hidden="true"></span>
        <span class="line">{t('home.pending', { count: app.pending.length })}</span>
        <button class="btn" onclick={() => (app.pending = [])}>{t('home.pendingClear')}</button>
      </div>
    {/if}
  </header>

  <div class="beam-h"></div>

  <div class="yard" bind:this={yard} style:--rack-scale={scale}>
  <div class="bay" aria-hidden="true"><div class="door"></div></div>
  <div class="rack" class:tight style:zoom={scale}>
    <div class="grid" bind:this={grid}>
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
  </div>
</section>

<style>
  .home {
    display: flex;
    flex-direction: column;
    height: 100%;
  }

  /* Brand | tab bay | waiting files: the bay takes all the width between
     the brand and the right edge, on a big window as on the smallest one
     (2.9.2, author). */
  header {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    align-items: center;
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

  .brand {
    justify-self: start;
  }

  /* A frame bolted round a recess: the same raised two-pixel bevel as the
     tool cards, a rivet in each corner, and inside it a channel of plain
     iron the tabs stand in, from the left (2.8.9, author). */
  .tab-bay {
    position: relative;
    display: flex;
    height: 46px;
    padding: 6px 18px;
    background: var(--tx-plate) 0 0 / 256px 256px var(--steel-3);
    box-shadow:
      inset 2px 2px 0 var(--steel-5),
      inset 3px 3px 0 var(--steel-4),
      inset -2px -2px 0 var(--steel-1),
      inset -3px -3px 0 var(--steel-2),
      0 0 0 1px var(--steel-0),
      2px 3px 0 color-mix(in srgb, var(--steel-0) 55%, transparent);
  }

  .rivet {
    position: absolute;
    width: var(--rivet);
    height: var(--rivet);
    background: var(--tx-rivet) 0 0 / 100% 100%;
  }

  .tl {
    top: 4px;
    left: 5px;
  }

  .tr {
    top: 4px;
    right: 5px;
  }

  .bl {
    bottom: 4px;
    left: 5px;
  }

  .br {
    bottom: 4px;
    right: 5px;
  }

  /* The recess: iron a shade darker than the frame, sunk into it. Its
     walls' shadow is an overlay, so the rust (painted over the background)
     stays in the shade too. */
  .channel {
    position: relative;
    display: flex;
    flex: 1;
    min-width: 0;
    padding: 0 6px;
    background:
      linear-gradient(rgb(0 0 0 / 0.16), rgb(0 0 0 / 0.16)),
      var(--tx-plate) 0 0 / 256px 256px var(--steel-2);
    box-shadow: 0 1px 0 var(--steel-4);
  }

  .channel::after {
    content: '';
    position: absolute;
    inset: 0;
    z-index: 0;
    box-shadow:
      inset 0 0 0 1px var(--steel-0),
      inset 2px 3px 0 rgb(0 0 0 / 0.45),
      inset 0 6px 8px rgb(0 0 0 / 0.3);
    pointer-events: none;
  }

  /* The channel's rust is darker than the frame's. */
  .channel :global(.rust-field) {
    filter: brightness(0.8);
  }

  .channel :global(.tabs) {
    position: relative;
    z-index: 1;
  }

  .display {
    justify-self: end;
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
     Texture: tools/gen_textures.py garage_door, drawn for the rack. Since the
     window resizes (2.4.2, author) the door covers the whole field under the
     header and is stretched with it. */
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

  /* The iron and rust under the header are one baked field (2.3.9, D-058:
     tools/gen_textures.py home_field) drawn for the largest window, 5K, with
     the rack of cards in its middle: rust everywhere, densest round the
     cards and thinning out away from them. It is shown centred and the rack
     sits centred on it, so the rust round each card stays under its card at
     any window size. The rust creeping in from the window frame moves with
     the window, so it is a wash here, not painted. */
  .yard {
    position: relative;
    display: flex;
    flex: 1;
    min-height: 0;
    overflow: hidden;
    background: var(--tx-rack-home) center / calc(5056px * var(--rack-scale, 1)) calc(2742px * var(--rack-scale, 1)) no-repeat, var(--steel-3);
    /* Darkest where the plate meets the girders, lighter towards the middle. */
    box-shadow:
      inset 0 0 0 1px var(--steel-0),
      /* Brown-grey, not the dark-crust maroon: a saturated wash read as a
         hard brush stroke (author, 2.1.2). */
      inset 0 0 90px 18px color-mix(in srgb, color-mix(in srgb, var(--rust-0) 45%, var(--steel-1)) 70%, transparent);
  }

  /* The rack keeps the layout the cards are made for (1116 × 672, the whole
     field at the minimum window) and stands in the middle. A bigger window
     zooms it as a whole (script above), so the cards keep their proportions
     and fill the window the way they fill the minimum one; the rust field
     is scaled by the same factor and stays under the cards. */
  .rack {
    position: relative;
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

  .rack.tight {
    padding-block: 14px 8px;
  }

  .rack.tight .grid {
    row-gap: 10px;
  }

  /* ---- Simple design (D-072): same boxes, no iron ---------------------- */
  :global(:root[data-design='simple']) .tab-bay {
    border-radius: var(--r-md);
    background: var(--surface-2);
    box-shadow: inset 0 0 0 1px var(--border-1);
  }

  :global(:root[data-design='simple']) .rivet {
    visibility: hidden;
  }

  :global(:root[data-design='simple']) .channel {
    background: none;
    box-shadow: none;
  }

  :global(:root[data-design='simple']) .channel::after {
    display: none;
  }

  /* No door: nothing rolls over the cards. */
  :global(:root[data-design='simple']) .bay {
    display: none;
  }

  :global(:root[data-design='simple']) .yard {
    background: transparent;
    box-shadow: none;
  }
</style>

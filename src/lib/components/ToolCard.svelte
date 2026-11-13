<!--
  One tool on the home rack: a riveted plate with the tool's glyph behind a
  small inset window, its name stamped below and a status lamp. Pressing it
  sinks the plate like a real key.
-->
<script lang="ts">
  import Icon from './Icon.svelte'
  import { seedOf, variedRustStyle } from '../rust'
  import { t } from '../i18n/index.svelte'
  import { TOOL_META } from '../tools/registry'
  import type { ToolId, ToolInfo } from '../types'

  let {
    id,
    index = 0,
    info,
    dimmed = false,
    highlighted = false,
    onopen,
  }: {
    id: ToolId
    index?: number
    info: ToolInfo | undefined
    dimmed?: boolean
    highlighted?: boolean
    onopen: (id: ToolId) => void
  } = $props()

  const status = $derived(info?.status ?? 'planned')
</script>

<!-- The slot carries the rust that gathers round the button (under all buttons). -->
<div class="slot">
<button
  class="card plate rusted"
  class:dimmed
  class:highlighted
  class:planned={status === 'planned'}
  style={variedRustStyle(seedOf(id), index)}
  style:--i={index}
  onclick={() => onopen(id)}
>
  <span class="rivet tl" aria-hidden="true"></span>
  <span class="rivet tr" aria-hidden="true"></span>
  <span class="rivet bl" aria-hidden="true"></span>
  <span class="rivet br" aria-hidden="true"></span>

  <span class="top">
    <span class="window well"><Icon d={TOOL_META[id].icon} size={24} /></span>
    <span class="meta">
      <span class="lamp-row">
        <span class="led" class:on={highlighted || status === 'ready' || status === 'preview'} aria-hidden="true"></span>
        <!-- No "Preview" stamp any more (2.7.16, author). -->
        {#if status === 'planned'}
          <span class="badge">{t('badge.planned', { phase: info?.phase ?? '?' })}</span>
        {/if}
      </span>
    </span>
  </span>
  <span class="nameplate"><span class="name stamp">{t(`tool.${id}.name`)}</span></span>
  <span class="desc">{t(`tool.${id}.desc`)}</span>
</button>
</div>

<style>
  .slot {
    position: relative;
    display: grid;
  }

  .card {
    z-index: 1;
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 6px;
    min-height: 140px;
    padding: 12px 14px 12px;
    border: 0;
    text-align: start;
    cursor: pointer;
    font-size: var(--fs-sm);
    /* Each module is cut from a different part of the sheet, so the rust
       spots do not repeat card after card. */
    /* A heavy plate (2.0.6): a two-pixel bevel, a dark outline and a hard
       pixel shadow, so it stands off the rusted rack like a real button. */
    box-shadow:
      inset 2px 2px 0 var(--steel-5),
      inset 3px 3px 0 var(--steel-4),
      inset -2px -2px 0 var(--steel-1),
      inset -3px -3px 0 var(--steel-2),
      0 0 0 1px var(--steel-0),
      var(--shadow-3);
    transition:
      filter var(--dur-fast) var(--ease-out),
      transform 90ms steps(3),
      box-shadow 90ms steps(3),
      opacity var(--dur-med) var(--ease-out);
  }

  /* Hover lifts the plate off the rack: it moves up-left, the shadow grows. */
  .card:hover {
    filter: brightness(1.06);
    transform: translate(-2px, -2px);
    box-shadow:
      inset 2px 2px 0 var(--steel-5),
      inset 3px 3px 0 var(--steel-4),
      inset -2px -2px 0 var(--steel-1),
      inset -3px -3px 0 var(--steel-2),
      0 0 0 1px var(--steel-0),
      6px 6px 0 color-mix(in srgb, var(--steel-0) 80%, transparent);
  }

  /* Pressed: flush with the rack, the bevel turns inward. */
  .card:active {
    transform: translate(3px, 3px);
    filter: brightness(0.94);
    transition-duration: 40ms;
    box-shadow:
      inset 3px 3px 0 var(--steel-0),
      inset 4px 4px 0 var(--steel-1),
      inset -2px -2px 0 var(--steel-4),
      0 0 0 1px var(--steel-0);
  }

  .card.highlighted {
    box-shadow:
      inset 2px 2px 0 var(--steel-5),
      inset -2px -2px 0 var(--steel-1),
      0 0 0 1px var(--steel-0),
      0 0 0 3px var(--hazard),
      var(--shadow-3);
  }

  .card.dimmed {
    opacity: 0.4;
    filter: grayscale(0.6);
  }

  .rivet {
    position: absolute;
    width: var(--rivet);
    height: var(--rivet);
    background: var(--tx-rivet) 0 0 / 100% 100%;
    z-index: 2;
  }
  .tl {
    top: 5px;
    left: 5px;
  }
  .tr {
    top: 5px;
    right: 5px;
  }
  .bl {
    bottom: 5px;
    left: 5px;
  }
  .br {
    bottom: 5px;
    right: 5px;
  }

  .top {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
  }

  .window {
    display: grid;
    place-items: center;
    width: 50px;
    height: 50px;
    /* A deeper display window with a lit glyph. */
    box-shadow: var(--sunken), inset 0 0 0 1px var(--steel-0);
    color: var(--lcd-text);
    transition:
      color var(--dur-med) steps(3),
      filter var(--dur-med) steps(3);
  }

  /* Hover lights the glyph like a backlit display. */
  .card:hover .window,
  .card.highlighted .window {
    color: var(--hazard);
    filter: drop-shadow(0 0 4px color-mix(in srgb, var(--hazard) 55%, transparent));
  }

  .card.planned .window {
    color: var(--lcd-faint);
  }

  .meta {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 6px;
    padding-right: 10px;
  }

  .lamp-row {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .badge {
    font-size: var(--fs-2xs);
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    color: var(--steel-1);
    text-shadow: var(--stamp-shadow);
  }

  /* The tool's name on an engraved nameplate across the plate, like the
     labels on rack gear: a sunken strip with the name stamped into it. */
  .nameplate {
    display: block;
    margin: 2px -4px 0;
    padding: 4px 6px 3px;
    background: color-mix(in srgb, var(--steel-1) 28%, transparent);
    box-shadow: inset 1px 1px 0 var(--steel-1), inset -1px -1px 0 var(--steel-4);
  }

  .name {
    display: block;
    font-size: var(--fs-lg);
    letter-spacing: 0.14em;
  }

  .desc {
    color: var(--ink-plate);
    opacity: 0.85;
    line-height: 1.35;
  }

  /* ---- Simple design (D-072): a flat card that does not move ----------- */
  :global(:root[data-design='simple']) .card,
  :global(:root[data-design='simple']) .card:hover,
  :global(:root[data-design='simple']) .card:active {
    border-radius: var(--r-md);
    box-shadow: 0 0 0 1px var(--border-1);
    filter: none;
    transform: none;
    transition:
      background-color var(--dur-fast) var(--ease-out),
      opacity var(--dur-med) var(--ease-out);
  }

  :global(:root[data-design='simple']) .card:hover {
    background: var(--surface-4);
    box-shadow: 0 0 0 1px var(--border-2);
  }

  :global(:root[data-design='simple']) .card.highlighted {
    box-shadow: 0 0 0 2px var(--accent);
  }

  :global(:root[data-design='simple']) .rivet {
    visibility: hidden;
  }

  :global(:root[data-design='simple']) .window {
    border-radius: var(--r-md);
    box-shadow: inset 0 0 0 1px var(--border-1);
  }

  :global(:root[data-design='simple']) .card:hover .window,
  :global(:root[data-design='simple']) .card.highlighted .window {
    color: var(--accent);
    filter: none;
  }

  :global(:root[data-design='simple']) .badge {
    color: var(--text-3);
  }

  :global(:root[data-design='simple']) .nameplate {
    background: none;
    box-shadow: none;
  }

  :global(:root[data-design='simple']) .desc {
    color: var(--text-2);
    opacity: 1;
  }
</style>

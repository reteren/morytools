<!--
  One tool on the home rack: a riveted plate with the tool's glyph behind a
  small inset window, its name stamped below and a status lamp. Pressing it
  sinks the plate like a real key.
-->
<script lang="ts">
  import Icon from './Icon.svelte'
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
  /** Module number etched in the corner, like a part number. */
  const serial = $derived(String(index + 1).padStart(2, '0'))
</script>

<button
  class="card plate rusted"
  class:dimmed
  class:highlighted
  class:planned={status === 'planned'}
  style:--i={index}
  data-rust={(index % 5) + 1}
  onclick={() => onopen(id)}
  title={t(`tool.${id}.desc`)}
>
  <span class="rivet tl" aria-hidden="true"></span>
  <span class="rivet tr" aria-hidden="true"></span>
  <span class="rivet bl" aria-hidden="true"></span>
  <span class="rivet br" aria-hidden="true"></span>

  <span class="top">
    <span class="window well"><Icon d={TOOL_META[id].icon} size={24} /></span>
    <span class="meta">
      <span class="serial">{serial}</span>
      <span class="lamp-row">
        <span class="led" class:on={highlighted || status === 'ready' || status === 'preview'} aria-hidden="true"></span>
        {#if status === 'preview'}
          <span class="badge">{t('badge.preview')}</span>
        {:else if status === 'planned'}
          <span class="badge">{t('badge.planned', { phase: info?.phase ?? '?' })}</span>
        {/if}
      </span>
    </span>
  </span>
  <span class="name stamp">{t(`tool.${id}.name`)}</span>
  <span class="desc">{t(`tool.${id}.desc`)}</span>
</button>

<style>
  .card {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 8px;
    min-height: 146px;
    padding: 14px 16px 16px;
    border: 0;
    text-align: start;
    cursor: pointer;
    font-size: var(--fs-sm);
    /* Each module is cut from a different part of the sheet, so the rust
       spots do not repeat card after card. */
    --plate-at: calc(var(--i) * 74px) calc(var(--i) * 46px);
    animation: bolt-in var(--dur-slow) var(--ease-clunk) backwards;
    animation-delay: calc(var(--i) * 30ms);
    transition:
      filter var(--dur-fast) var(--ease-out),
      opacity var(--dur-med) var(--ease-out);
  }

  /* Modules are bolted on in order when the rack appears. */
  @keyframes bolt-in {
    from {
      opacity: 0;
      transform: translateY(-6px);
    }
  }

  .card:hover {
    filter: brightness(1.07);
  }

  .card:active {
    box-shadow: var(--pressed);
    transform: translateY(1px);
  }

  .card.highlighted {
    box-shadow: var(--raised), 0 0 0 2px var(--hazard);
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
    width: 46px;
    height: 46px;
    color: var(--lcd-dim);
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

  .serial {
    font-family: var(--font-mono);
    font-size: var(--fs-2xs);
    color: var(--steel-1);
    text-shadow: var(--stamp-shadow);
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

  .name {
    font-size: var(--fs-md);
    margin-top: 2px;
  }

  .desc {
    color: var(--ink-plate);
    opacity: 0.85;
    line-height: 1.35;
  }
</style>

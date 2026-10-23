<script lang="ts">
  import Icon from './Icon.svelte'
  import { t } from '../i18n/index.svelte'
  import { TOOL_META } from '../tools/registry'
  import type { ToolId, ToolInfo } from '../types'

  let {
    id,
    info,
    dimmed = false,
    highlighted = false,
    onopen,
  }: {
    id: ToolId
    info: ToolInfo | undefined
    dimmed?: boolean
    highlighted?: boolean
    onopen: (id: ToolId) => void
  } = $props()

  const status = $derived(info?.status ?? 'planned')
</script>

<button
  class="card"
  class:dimmed
  class:highlighted
  class:planned={status === 'planned'}
  onclick={() => onopen(id)}
  title={t(`tool.${id}.desc`)}
>
  <span class="icon"><Icon d={TOOL_META[id].icon} size={26} /></span>
  <span class="name">{t(`tool.${id}.name`)}</span>
  <span class="desc">{t(`tool.${id}.desc`)}</span>
  {#if status === 'preview'}
    <span class="badge preview">{t('badge.preview')}</span>
  {:else if status === 'planned'}
    <span class="badge">{t('badge.planned', { phase: info?.phase ?? '?' })}</span>
  {/if}
</button>

<style>
  .card {
    position: relative;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 6px;
    min-height: 132px;
    padding: 16px;
    text-align: start;
    border: 1px solid var(--border-1);
    border-radius: var(--r-lg);
    background: var(--surface-1);
    cursor: pointer;
    transition:
      transform var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out),
      opacity var(--dur-med) var(--ease-out);
  }

  .card:hover {
    border-color: var(--border-3);
    transform: translateY(-1px);
  }

  .card.highlighted {
    border-color: var(--accent);
    box-shadow: 0 0 0 1px var(--accent-soft);
  }

  .card.dimmed {
    opacity: 0.35;
  }

  .card.planned .icon {
    color: var(--text-3);
  }

  .icon {
    display: grid;
    place-items: center;
    width: 42px;
    height: 42px;
    border-radius: var(--r-md);
    background: var(--accent-soft);
    color: var(--accent);
  }

  .name {
    font-size: var(--fs-lg);
    font-weight: 600;
  }

  .desc {
    font-size: var(--fs-sm);
    color: var(--text-2);
    line-height: 1.35;
  }

  .badge {
    position: absolute;
    top: 12px;
    inset-inline-end: 12px;
    padding: 2px 8px;
    border-radius: var(--r-pill);
    font-size: var(--fs-2xs);
    color: var(--text-2);
    background: var(--overlay-1);
  }

  .badge.preview {
    color: var(--warn);
  }
</style>

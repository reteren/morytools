<!-- Where on the page: a 3 × 3 grid of positions (page numbers, watermark). -->
<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'
  import type { PdfPosition } from '../../lib/types'

  let {
    value,
    onChange,
    allowed,
    disabled = false,
  }: { value: PdfPosition; onChange: (p: PdfPosition) => void; allowed?: PdfPosition[]; disabled?: boolean } = $props()

  const ALL: PdfPosition[] = ['topLeft', 'top', 'topRight', 'left', 'center', 'right', 'bottomLeft', 'bottom', 'bottomRight']
</script>

<div class="grid" role="radiogroup" aria-label={t('pdf.position')}>
  {#each ALL as p (p)}
    {#if !allowed || allowed.includes(p)}
      <button
        class="cell"
        class:on={p === value}
        role="radio"
        aria-checked={p === value}
        title={t(`pdf.position.${p}`)}
        {disabled}
        onclick={() => onChange(p)}
      ><span class="dot"></span></button>
    {:else}
      <span class="cell off"></span>
    {/if}
  {/each}
</div>

<style>
  .grid {
    display: grid;
    grid-template-columns: repeat(3, 28px);
    gap: 3px;
    padding: 4px;
    width: max-content;
    border: 1px solid var(--border-1);
    border-radius: var(--r-sm);
    background: var(--surface-2);
  }

  .cell {
    display: grid;
    place-items: center;
    width: 28px;
    height: 22px;
    padding: 0;
    border: 0;
    border-radius: var(--r-xs);
    background: none;
    cursor: pointer;
  }

  .cell:hover:not(:disabled) {
    background: var(--hover);
  }

  .cell.off {
    cursor: default;
  }

  .dot {
    width: 8px;
    height: 8px;
    border-radius: var(--r-pill);
    background: var(--border-2);
  }

  .cell.on .dot {
    background: var(--accent);
  }
</style>

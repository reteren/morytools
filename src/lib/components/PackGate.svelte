<!--
  The plate a tool shows while a pack it needs is missing (3.1.0, author:
  "until the pack is downloaded, the tool shows a plate saying the pack must
  be installed, with an install button"): what is missing, why, one key.
-->
<script lang="ts">
  import { t } from '../i18n/index.svelte'
  import type { BundleId } from '../stores/packs.svelte'
  import PackBundle from './PackBundle.svelte'

  let {
    bundles,
    reason,
    note,
    onChange,
  }: { bundles: BundleId[]; reason?: string; note?: string; onChange?: (installed: boolean) => void } = $props()
</script>

<div class="gate plate rusted">
  <strong class="stamp">{t('gate.title')}</strong>
  {#if reason}<p class="small">{reason}</p>{/if}
  {#each bundles as id (id)}
    <PackBundle {id} {onChange} />
  {/each}
  <p class="muted small">{note ?? t('gate.note')}</p>
</div>

<style>
  .gate {
    display: flex;
    flex-direction: column;
    gap: 10px;
    width: min(460px, 100%);
    margin: auto;
    padding: 18px 22px;
  }

  .small {
    margin: 0;
    font-size: var(--fs-sm);
  }
</style>

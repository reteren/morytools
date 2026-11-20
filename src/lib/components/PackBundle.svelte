<!--
  A bundle of packs installed with one key (3.1.0): status, Install (the
  missing packs, one after another), Remove, and the single packs under
  Details for "Install from file…". Used in Settings → Packs and, inside a
  PackGate, by every tool that needs a pack.
-->
<script lang="ts">
  import { onMount } from 'svelte'

  import { t } from '../i18n/index.svelte'
  import { formatBytes } from '../format'
  import {
    type BundleId,
    bundlePacks,
    cancelPack,
    downloadPacks,
    missingOf,
    packInfo,
    packs,
    refreshPacks,
    removeBundle,
  } from '../stores/packs.svelte'
  import JobProgress from './JobProgress.svelte'
  import PackCard from './PackCard.svelte'

  let {
    id,
    open = false,
    onChange,
  }: { id: BundleId; open?: boolean; onChange?: (installed: boolean) => void } = $props()

  onMount(() => {
    if (packs.infos.length === 0) void refreshPacks()
  })

  const members = $derived(bundlePacks(id))
  const name = $derived(t(`bundle.${id}.name`))
  const missing = $derived(missingOf(members))
  const installedCount = $derived(members.filter((p) => packInfo(p)?.installed).length)
  const installedBytes = $derived(members.reduce((n, p) => n + (packInfo(p)?.installed?.size ?? 0), 0))
  const complete = $derived(members.length > 0 && installedCount === members.length)
  const active = $derived(packs.active && members.includes(packs.active.id) ? packs.active : null)
  const waiting = $derived(packs.queue.filter((p) => members.includes(p)))
  const busy = $derived(!!active || waiting.length > 0)

  // Tell the tool when one of its packs comes or goes.
  let seen: number | null = null
  $effect(() => {
    if (packs.infos.length === 0) return
    if (seen !== null && seen !== installedCount) onChange?.(complete)
    seen = installedCount
  })

  function stop(): void {
    for (const p of waiting) cancelPack(p)
    if (active) cancelPack(active.id)
  }

  const step = $derived(
    !active
      ? t('pack.queued')
      : waiting.length > 0
        ? t('bundle.step', { pack: t(`pack.${active.id}.name`), left: waiting.length })
        : t(`pack.${active.id}.name`),
  )
</script>

<div class="bundle plate">
  <div class="head">
    <span class="led" class:on={complete} aria-hidden="true"></span>
    <strong class="stamp">{name}</strong>
    <span class="muted small">
      {#if !packs.loaded}
        {t('pack.checking')}
      {:else if complete}
        {t('bundle.installed', { size: formatBytes(installedBytes) })}
      {:else if installedCount > 0}
        {t('bundle.partly', { count: installedCount, total: members.length })}
      {:else}
        {t('pack.notInstalled')}
      {/if}
    </span>
  </div>
  <p class="muted small">{t(`bundle.${id}.desc`)}</p>

  {#if !packs.loaded}
    <!-- nothing to press until we know what is installed -->
  {:else if busy}
    {#if active}
      <JobProgress fileName={step} fraction={active.progress} cancelling={active.cancelling} onCancel={stop} />
    {:else}
      <div class="actions">
        <span class="muted small">{step}</span>
        <button class="btn" onclick={stop}>{t('pack.unqueue')}</button>
      </div>
    {/if}
  {:else}
    <div class="actions">
      {#if missing.ids.length > 0}
        <button class="btn primary" onclick={() => void downloadPacks(missing.ids)}>
          {t(installedCount > 0 ? 'bundle.installRest' : 'bundle.install', { size: formatBytes(missing.bytes) })}
        </button>
      {/if}
      {#if installedCount > 0}
        <button class="btn" onclick={() => void removeBundle(id)}>{t('pack.remove')}</button>
      {/if}
    </div>
  {/if}

  {#if members.length > 0}
    <details {open}>
      <summary class="small muted">{t('bundle.details', { count: members.length })}</summary>
      <div class="members">
        {#each members as p (p)}
          <PackCard id={p} compact />
        {/each}
      </div>
    </details>
  {/if}
</div>

<style>
  .bundle {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px 18px;
  }

  /* Bolted to the cabinet: a rivet in each corner. */
  .bundle::after {
    content: '';
    position: absolute;
    inset: 3px;
    pointer-events: none;
    background:
      var(--tx-rivet) left top / var(--rivet) var(--rivet) no-repeat,
      var(--tx-rivet) right top / var(--rivet) var(--rivet) no-repeat,
      var(--tx-rivet) left bottom / var(--rivet) var(--rivet) no-repeat,
      var(--tx-rivet) right bottom / var(--rivet) var(--rivet) no-repeat;
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .head .small {
    margin-inline-start: auto;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .members {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin-top: 6px;
  }

  summary {
    cursor: pointer;
  }

  .small {
    margin: 0;
    font-size: var(--fs-sm);
  }
</style>

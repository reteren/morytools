<!--
  One pack (docs/ARCHITECTURE.md, "Пакеты"): status, Download (asks to
  allow the network when it is off), Install from file…, Remove, with progress
  and cancel. The work runs in stores/packs.svelte.ts, so it outlives the card.
  Used in Settings → Packs and by tools that need the pack (Upscale).
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { open } from '@tauri-apps/plugin-dialog'

  import { t } from '../i18n/index.svelte'
  import { formatBytes } from '../format'
  import {
    cancelPack,
    downloadPacks,
    installPackFromFile,
    packInfo,
    packs,
    refreshPacks,
    removePack,
  } from '../stores/packs.svelte'
  import JobProgress from './JobProgress.svelte'

  let {
    id,
    compact = false,
    onChange,
  }: { id: string; compact?: boolean; onChange?: (installed: boolean) => void } = $props()

  const info = $derived(packInfo(id) ?? null)
  const active = $derived(packs.active?.id === id ? packs.active : null)
  const queued = $derived(packs.queue.includes(id))
  const name = $derived(t(`pack.${id}.name`))

  onMount(() => {
    if (packs.infos.length === 0) void refreshPacks()
  })

  // Tell the tool when this pack comes or goes.
  let seen: boolean | null = null
  $effect(() => {
    void packs.changed
    const installed = !!info?.installed
    if (seen !== null && seen !== installed) onChange?.(installed)
    seen = installed
  })

  async function fromFile(): Promise<void> {
    const path = await open({ filters: [{ name: t('pack.fileFilter'), extensions: ['zip', 'whl', 'onnx', 'msi', 'conda', 'traineddata'] }] })
    if (typeof path === 'string') void installPackFromFile(id, path)
  }
</script>

<div class="pack plate" class:compact>
  <div class="head">
    <span class="led" class:on={!!info?.installed} aria-hidden="true"></span>
    <strong class="stamp">{name}</strong>
    <span class="muted small">
      {#if !packs.loaded}
        {t('pack.checking')}
      {:else if info?.installed}
        {t('pack.installed', { version: info.installed.version, size: formatBytes(info.installed.size) })}
      {:else if queued}
        {t('pack.queued')}
      {:else}
        {t('pack.notInstalled')}
      {/if}
    </span>
  </div>
  {#if !compact}
    <p class="muted small">{t(`pack.${id}.desc`)}</p>
    {#if info?.installed && info.installed.licenses.length > 0}
      <p class="muted small">{t('pack.licenses', { files: info.installed.licenses.join(', ') })}</p>
    {/if}
  {/if}

  {#if !packs.loaded}
    <!-- nothing to press until we know what is installed -->
  {:else if active}
    <JobProgress
      fileName={name}
      fraction={active.progress}
      cancelling={active.cancelling}
      onCancel={() => cancelPack(id)}
    />
  {:else}
    <div class="actions">
      {#if queued}
        <button class="btn" onclick={() => cancelPack(id)}>{t('pack.unqueue')}</button>
      {:else if !info?.installed && info?.downloadSize}
        <button class="btn primary" onclick={() => void downloadPacks([id])}>
          {t('pack.download', { size: formatBytes(info.downloadSize) })}
        </button>
      {/if}
      {#if !compact || !info?.installed}
        <button class="btn" disabled={!!packs.active} onclick={fromFile}>{t('pack.fromFile')}</button>
      {/if}
      {#if info?.installed}
        <button class="btn" onclick={() => void removePack(id)}>{t('pack.remove')}</button>
      {/if}
    </div>
  {/if}
</div>

<style>
  .pack {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px 18px;
  }

  /* Bolted to the cabinet: a rivet in each corner. */
  .pack::after {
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
    gap: 8px;
  }

  .compact {
    flex-direction: row;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    padding: 8px 18px;
  }

  .compact .head {
    flex: 1 1 260px;
  }

  .small {
    margin: 0;
    font-size: var(--fs-sm);
  }
</style>

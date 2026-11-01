<!--
  One pack (docs/ARCHITECTURE.md, "Пакеты"): status, Download (when the
  network is allowed), Install from file…, Remove, with progress and cancel.
  Used in Settings → Packs and by tools that need the pack (Upscale).
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { open } from '@tauri-apps/plugin-dialog'

  import { errorText, t } from '../i18n/index.svelte'
  import * as ipc from '../ipc'
  import { formatBytes } from '../format'
  import { app, toast } from '../stores/app.svelte'
  import type { PackInfo } from '../types'
  import JobProgress from './JobProgress.svelte'

  let { id, onChange }: { id: string; onChange?: (installed: boolean) => void } = $props()

  let info = $state<PackInfo | null>(null)
  let jobId = $state<string | null>(null)
  let progress = $state(0)
  let cancelling = $state(false)

  const name = $derived(t(`pack.${id}.name`))
  const network = $derived(app.settings?.privacy.allowNetwork ?? false)

  async function refresh(): Promise<void> {
    try {
      info = (await ipc.listPacks()).find((p) => p.id === id) ?? null
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  onMount(() => {
    void refresh()
    const un = ipc.onJobProgress((p) => {
      if (p.jobId === jobId) progress = p.fraction
    })
    return () => {
      if (jobId) void ipc.cancelJob(jobId)
      un.then((f) => f())
    }
  })

  async function run(task: (job: string) => Promise<unknown>): Promise<void> {
    if (jobId) return
    const job = ipc.newJobId(`pack-${id}`)
    jobId = job
    progress = 0
    cancelling = false
    try {
      await task(job)
      toast(t('pack.done', { name }))
    } catch (e) {
      const err = ipc.asMoryError(e)
      if (err.code !== 'cancelled') toast(errorText(err))
    } finally {
      jobId = null
      await refresh()
      onChange?.(!!info?.installed)
    }
  }

  function download(): void {
    void run((job) => ipc.installPack(job, id))
  }

  async function fromFile(): Promise<void> {
    const path = await open({ filters: [{ name: t('pack.fileFilter'), extensions: ['zip', 'whl', 'onnx'] }] })
    if (typeof path === 'string') void run((job) => ipc.installPackFile(job, path))
  }

  async function remove(): Promise<void> {
    try {
      await ipc.removePack(id)
      toast(t('pack.removed', { name }))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
    await refresh()
    onChange?.(false)
  }

  function cancel(): void {
    if (!jobId) return
    cancelling = true
    void ipc.cancelJob(jobId)
  }
</script>

<div class="pack plate">
  <div class="head">
    <span class="led" class:on={!!info?.installed} aria-hidden="true"></span>
    <strong class="stamp">{name}</strong>
    <span class="muted small">
      {#if info?.installed}
        {t('pack.installed', { version: info.installed.version, size: formatBytes(info.installed.size) })}
      {:else}
        {t('pack.notInstalled')}
      {/if}
    </span>
  </div>
  <p class="muted small">{t(`pack.${id}.desc`)}</p>
  {#if info?.installed && info.installed.licenses.length > 0}
    <p class="muted small">{t('pack.licenses', { files: info.installed.licenses.join(', ') })}</p>
  {/if}

  {#if jobId}
    <JobProgress fileName={name} fraction={progress} {cancelling} onCancel={cancel} />
  {:else}
    <div class="actions">
      {#if !info?.installed && info?.downloadSize}
        <button class="btn primary" disabled={!network} onclick={download}>
          {t('pack.download', { size: formatBytes(info.downloadSize) })}
        </button>
      {/if}
      <button class="btn" onclick={fromFile}>{t('pack.fromFile')}</button>
      {#if info?.installed}
        <button class="btn" onclick={remove}>{t('pack.remove')}</button>
      {/if}
    </div>
    {#if !info?.installed && !network}
      <p class="muted small">{t('pack.networkOff')}</p>
    {/if}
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

  .small {
    margin: 0;
    font-size: var(--fs-sm);
  }
</style>

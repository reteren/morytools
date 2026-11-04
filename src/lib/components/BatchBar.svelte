<!--
  The batch queue's panel in a tool (Phase 12): before a run, the "save each
  file as it is done" switch; while it runs, how far it got (files, not
  percent of one file), Pause / Resume and Cancel; at the end the report.
  The queue itself: src/lib/batch.svelte.ts.
-->
<script lang="ts">
  import { batchPrefs, type Batch } from '../batch.svelte'
  import { errorText, t } from '../i18n/index.svelte'
  import { formatBytes, formatDelta, formatDuration } from '../format'
  import SawSpinner from './SawSpinner.svelte'

  let { batch, onClose }: { batch: Batch | null; onClose: () => void } = $props()

  const percent = $derived(batch ? Math.round(batch.fraction * 100) : 0)
</script>

<div class="batch">
  {#if !batch || batch.finished}
    <label class="check">
      <input type="checkbox" bind:checked={batchPrefs.saveAsDone} disabled={!!batch && !batch.finished} />
      {t('batch.saveAsDone')}
    </label>
  {/if}

  {#if batch && !batch.finished}
    <div class="head">
      <span class="led on" class:hot={!batch.paused} aria-hidden="true"></span>
      <span class="name">
        {batch.paused ? t('batch.paused') : t('batch.running')}
        · {t('batch.count', { done: batch.finishedCount, total: batch.total })}
      </span>
      <span class="percent">{t('progress.percent', { percent })}</span>
    </div>
    <div class="cut">
      <div
        class="slot well"
        role="progressbar"
        aria-valuemin="0"
        aria-valuemax={batch.total}
        aria-valuenow={batch.finishedCount}
        aria-label={t('batch.label')}
      >
        <div class="fill" style:--p="{batch.fraction * 100}%"></div>
        <div class="rider" style:left="{batch.fraction * 100}%">
          <SawSpinner size={22} spinning={!batch.paused && !batch.stopping} />
        </div>
      </div>
    </div>
    <p class="small tally">
      {t('batch.tally', { done: batch.done, failed: batch.failed, running: batch.running })}
    </p>
    <div class="actions">
      {#if batch.paused}
        <button class="btn" onclick={() => batch.resume()}>{t('batch.resume')}</button>
      {:else}
        <button class="btn" disabled={batch.stopping} onclick={() => batch.pause()}>{t('batch.pause')}</button>
      {/if}
      <button class="btn" disabled={batch.stopping} onclick={() => batch.cancel()}>
        {batch.stopping ? t('progress.cancelling') : t('action.cancel')}
      </button>
    </div>
  {:else if batch}
    <fieldset class="report">
      <legend>{t('batch.report')}</legend>
      <dl>
        <dt>{t('batch.done')}</dt>
        <dd>{batch.done} / {batch.total}</dd>
        {#if batch.failed > 0}
          <dt>{t('batch.failed')}</dt>
          <dd class="bad">{batch.failed}</dd>
        {/if}
        {#if batch.skipped > 0}
          <dt>{t('batch.skipped')}</dt>
          <dd>{batch.skipped}</dd>
        {/if}
        {#if batch.cancelled > 0}
          <dt>{t('batch.cancelled')}</dt>
          <dd>{batch.cancelled}</dd>
        {/if}
        <dt>{t('batch.time')}</dt>
        <dd>{formatDuration(batch.elapsedMs)}</dd>
        {#if batch.bytesIn > 0 && batch.bytesOut > 0}
          <dt>{t('batch.size')}</dt>
          <dd>
            {formatBytes(batch.bytesIn)} → {formatBytes(batch.bytesOut)}
            ({formatDelta(batch.bytesIn, batch.bytesOut)})
          </dd>
        {/if}
      </dl>
      {#if batch.failures.length > 0}
        <ul class="failures well">
          {#each batch.failures as f, i (i)}
            <li><span class="fname">{f.name}</span> <span class="why">{errorText(f.error)}</span></li>
          {/each}
        </ul>
      {/if}
      <button class="btn" onclick={onClose}>{t('batch.close')}</button>
    </fieldset>
  {/if}
</div>

<style>
  .batch {
    display: grid;
    gap: 8px;
    font-size: var(--fs-sm);
  }

  .check {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .head {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .percent {
    min-width: 44px;
    padding: 2px 6px;
    font-family: var(--font-mono);
    color: var(--hazard);
    text-align: end;
    font-variant-numeric: tabular-nums;
    background: var(--well-0);
    box-shadow: var(--sunken);
  }

  .cut {
    display: flex;
    align-items: center;
  }

  .slot {
    position: relative;
    flex: 1;
    height: 10px;
    margin-right: 12px;
  }

  .fill {
    position: absolute;
    inset: 2px;
    clip-path: inset(0 calc(100% - var(--p)) 0 0);
    background: var(--tx-hazard) 0 0 / 16px 16px var(--hazard);
    transition: clip-path var(--dur-med) linear;
  }

  .rider {
    position: absolute;
    top: 50%;
    transform: translate(-50%, -60%);
    transition: left var(--dur-med) linear;
    z-index: 1;
  }

  .tally {
    margin: 0;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .report {
    display: grid;
    gap: 8px;
  }

  dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 2px 10px;
    margin: 0;
  }

  dt {
    color: var(--text-2);
  }

  dd {
    margin: 0;
    font-variant-numeric: tabular-nums;
  }

  .bad {
    color: var(--rust-0);
    font-weight: 700;
  }

  .failures {
    max-height: 160px;
    margin: 0;
    padding: 6px 8px;
    overflow: auto;
    list-style: none;
  }

  .failures li + li {
    margin-top: 4px;
  }

  .fname {
    font-weight: 700;
  }

  .why {
    color: var(--text-2);
  }
</style>

<!--
  Progress of one job: a slot cut into the plate, filled with hot hazard
  stripe as the work advances, and the saw riding the leading edge, spinning
  and throwing sparks back over what it has already cut.
-->
<script lang="ts">
  import { t } from '../i18n/index.svelte'
  import SawSpinner from './SawSpinner.svelte'

  let {
    fileName,
    fraction,
    cancelling,
    onCancel,
    label,
  }: {
    fileName: string
    fraction: number
    cancelling: boolean
    /** Without it there is no Cancel key (the installer: an install is not stopped halfway). */
    onCancel?: () => void
    /** The line above the slot, instead of "Processing <file>". */
    label?: string
  } = $props()

  const known = $derived(Number.isFinite(fraction))
  const clamped = $derived(known ? Math.min(1, Math.max(0, fraction)) : 0)
  const percent = $derived(Math.round(clamped * 100))
</script>

<div class="job-progress">
  <div class="head">
    <span class="led hot on" aria-hidden="true"></span>
    <span class="name">{label ?? t('progress.file', { name: fileName })}</span>
    <span class="percent">{t('progress.percent', { percent })}</span>
  </div>
  <div class="cut">
    <div
      class="slot well"
      role="progressbar"
      aria-valuemin="0"
      aria-valuemax="100"
      aria-valuenow={known ? percent : undefined}
      aria-label={t('progress.label', { name: fileName })}
    >
      <div class="fill" class:indeterminate={!known} style:--p="{known ? clamped * 100 : 100}%"></div>
      {#if known}
        <div class="rider" style:left="{clamped * 100}%">
          <SawSpinner size={30} spinning={!cancelling} />
        </div>
      {/if}
    </div>
    {#if onCancel}
      <button class="btn" disabled={cancelling} onclick={onCancel}>
        {cancelling ? t('progress.cancelling') : t('action.cancel')}
      </button>
    {/if}
  </div>
</div>

<style>
  .job-progress {
    display: grid;
    gap: 8px;
    font-size: var(--fs-sm);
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

  /* A tiny inset readout, legible on a plate and in a well alike. */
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
    gap: 14px;
  }

  .slot {
    position: relative;
    flex: 1;
    height: 12px;
    /* the saw overhangs the slot; leave it room to the right */
    margin-right: 15px;
  }

  .fill {
    position: absolute;
    inset: 2px;
    /* Revealed by a clip, not resized: no layout work per progress tick. */
    clip-path: inset(0 calc(100% - var(--p)) 0 0);
    background: var(--tx-hazard) 0 0 / 16px 16px var(--hazard);
    box-shadow: inset 0 1px 0 rgb(255 255 255 / 0.35), 0 0 6px color-mix(in srgb, var(--hot) 60%, transparent);
    transition: clip-path var(--dur-med) linear;
  }

  /* Unknown length: the stripes travel instead. */
  .indeterminate {
    animation: stripes 0.6s linear infinite;
    opacity: 0.8;
  }

  .rider {
    position: absolute;
    top: 50%;
    transform: translate(-50%, -62%);
    transition: left var(--dur-med) linear;
    z-index: 1;
  }

  @keyframes stripes {
    to {
      background-position: 16px 0;
    }
  }
</style>

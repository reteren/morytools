<script lang="ts">
  import { t } from '../i18n/index.svelte'

  let {
    fileName,
    fraction,
    cancelling,
    onCancel,
  }: {
    fileName: string
    fraction: number
    cancelling: boolean
    onCancel: () => void
  } = $props()

  const percent = $derived(Number.isFinite(fraction) ? Math.round(Math.min(1, Math.max(0, fraction)) * 100) : 0)
</script>

<div class="job-progress">
  <span>{t('progress.file', { name: fileName })}</span>
  <progress max="100" value={percent} aria-label={t('progress.label', { name: fileName })}></progress>
  <span>{t('progress.percent', { percent })}</span>
  <button class="btn" disabled={cancelling} onclick={onCancel}>
    {cancelling ? t('progress.cancelling') : t('action.cancel')}
  </button>
</div>

<style>
  .job-progress {
    display: grid;
    gap: var(--grid-gap);
    font-size: var(--fs-sm);
  }

  progress {
    width: 100%;
    accent-color: var(--accent);
  }
</style>

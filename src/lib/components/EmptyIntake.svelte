<!--
  Empty state of a tool's work area: how to bring files in, plus a button
  for the file picker (the same as Ctrl+O).
-->
<script lang="ts">
  import { t } from '../i18n/index.svelte'
  import { openFilesDialog } from '../stores/app.svelte'
</script>

<div class="intake">
  <p class="muted">{t('files.empty')}</p>
  <button class="btn primary" onclick={() => void openFilesDialog()}>{t('files.open')}</button>
</div>

<style>
  .intake {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 12px;
    max-width: 280px;
    text-align: center;
  }

  p {
    margin: 0;
  }
</style>

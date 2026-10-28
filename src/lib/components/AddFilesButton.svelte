<!--
  Bottom of a tool's file list: the file picker (the same as Ctrl+O), so more
  files can be added without drag & drop or Ctrl+V once the list is not empty.
-->
<script lang="ts">
  import { t } from '../i18n/index.svelte'
  import { openFilesDialog } from '../stores/app.svelte'
</script>

<button class="btn ghost add" onclick={() => void openFilesDialog()}>+ {t('files.add')}</button>

<style>
  .btn.add {
    width: 100%;
    justify-content: center;
    border: 1px dashed var(--border-2);
  }
</style>

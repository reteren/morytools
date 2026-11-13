<!--
  Empty state of a tool's work area: how to bring files in, plus a button
  for the file picker (the same as Ctrl+O). Drawn as an idle display in a
  hazard-marked loading slot: a dark lamp, a "no input" readout and a
  blinking cursor waiting for the first file.
-->
<script lang="ts">
  import { t } from '../i18n/index.svelte'
  import { openFilesDialog } from '../stores/app.svelte'
</script>

<div class="intake">
  <div class="slot hazard-edge">
    <div class="readout">
      <span class="led" aria-hidden="true"></span>
      <span class="status">{t('files.noInput')}</span>
      <span class="cursor" aria-hidden="true"></span>
    </div>
    <p class="muted">{t('files.empty')}</p>
  </div>
  <button class="btn primary" onclick={() => void openFilesDialog()}>{t('files.open')}</button>
</div>

<style>
  .intake {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 14px;
    max-width: 300px;
    text-align: center;
  }

  /* The loading slot, edged with thin hazard stripes. */
  .slot {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    padding: 18px 22px;
    background: color-mix(in srgb, var(--well-0) 70%, transparent);
    box-shadow: var(--sunken);
  }

  .readout {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--hazard);
    font-family: var(--font-mono);
    font-size: var(--fs-sm);
    font-weight: 700;
    letter-spacing: 0.14em;
    text-transform: uppercase;
  }

  .status {
    text-shadow: 0 0 6px color-mix(in srgb, var(--hazard) 45%, transparent);
  }

  /* A block cursor that blinks hard, on/off, like an old terminal. */
  .cursor {
    width: 8px;
    height: 13px;
    background: var(--hazard);
    animation: blink 1060ms steps(1, end) infinite;
  }

  @keyframes blink {
    50% {
      opacity: 0;
    }
  }

  p {
    margin: 0;
  }

  @media (prefers-reduced-motion: reduce) {
    .cursor {
      animation: none;
    }
  }
  /* ---- Simple design (D-072): a plain caption, no terminal --------------- */
  :global(:root[data-design='simple']) .slot {
    border-radius: var(--r-lg);
    background: var(--surface-1);
  }

  :global(:root[data-design='simple']) .readout {
    color: var(--text-2);
  }

  :global(:root[data-design='simple']) .status {
    text-shadow: none;
  }

  :global(:root[data-design='simple']) .cursor {
    visibility: hidden;
    animation: none;
  }
</style>

<!--
  Before/after comparison: the "after" image is clipped to the right of the
  handle. Used by Resize, Compress, Upscale and Remove background (answer 8).
  Both images are drawn into the same box with object-fit: contain, so a
  smaller result (Resize) is shown at the same display size as the original.
-->
<script lang="ts">
  import { t } from '../i18n/index.svelte'

  let { before, after }: { before: string; after: string } = $props()
  let position = $state(50)
</script>

<div class="compare" style="--pos: {position}%">
  <img class="layer" src={before} alt={t('compare.before')} draggable="false" />
  <img class="layer after" src={after} alt={t('compare.after')} draggable="false" />
  <div class="handle" aria-hidden="true"></div>
  <span class="tag start">{t('compare.before')}</span>
  <span class="tag end">{t('compare.after')}</span>
  <input
    class="range"
    type="range"
    min="0"
    max="100"
    step="0.1"
    bind:value={position}
    aria-label={`${t('compare.before')} / ${t('compare.after')}`}
  />
</div>

<style>
  .compare {
    position: relative;
    width: 100%;
    height: 100%;
    overflow: hidden;
    user-select: none;
  }

  .layer {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: contain;
  }

  .after {
    clip-path: inset(0 0 0 var(--pos));
  }

  .handle {
    position: absolute;
    top: 0;
    bottom: 0;
    left: var(--pos);
    width: 4px;
    margin-left: -2px;
    background: var(--tx-hazard) 0 0 / 16px 16px var(--hazard);
    box-shadow: 0 0 0 1px var(--hazard-ink);
    pointer-events: none;
  }

  .tag {
    position: absolute;
    top: 10px;
    padding: 2px 8px;
    font-size: var(--fs-2xs);
    font-weight: 700;
    letter-spacing: var(--track-stamp);
    text-transform: uppercase;
    color: var(--lcd-text);
    background: var(--well-0);
    box-shadow: inset 0 0 0 1px var(--steel-0), var(--shadow-2);
    pointer-events: none;
  }

  .tag.start {
    left: 10px;
  }

  .tag.end {
    right: 10px;
  }

  /* The whole area is the slider's hit target; the thumb is the visible line. */
  .range {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    margin: 0;
    opacity: 0;
    cursor: ew-resize;
  }
</style>

<!-- A compact progress cut for file-list rows; the saw rides its leading edge. -->
<script lang="ts">
  import SawSpinner from './SawSpinner.svelte'

  let { fraction, size = 14 }: { fraction: number; size?: number } = $props()
  const known = $derived(Number.isFinite(fraction))
  const clamped = $derived(known ? Math.min(1, Math.max(0, fraction)) : 0)
</script>

<span class="saw-bar" style:--p="{clamped * 100}%" aria-hidden="true">
  <span class="fill" class:indeterminate={!known}></span>
  <span class="rider" style:left={known ? `clamp(8px, ${clamped * 100}%, calc(100% - 8px))` : '50%'}>
    <SawSpinner {size} spill={8} throwAngle={190} />
  </span>
</span>

<style>
  .saw-bar {
    position: absolute;
    /* 6px row inset + 40px thumbnail + 8px gap. */
    left: 54px;
    right: 6px;
    bottom: 2px;
    height: 4px;
    background: var(--well-0);
    box-shadow: var(--sunken);
    pointer-events: none;
  }

  .fill {
    position: absolute;
    inset: 1px;
    /* Revealed by a clip, not resized: no layout work per progress tick. */
    clip-path: inset(0 calc(100% - var(--p)) 0 0);
    background: var(--hot);
    transition: clip-path var(--dur-med) linear;
  }

  .fill.indeterminate {
    clip-path: none;
    background: var(--tx-hazard) 0 0 / 16px 16px var(--hazard);
    animation: stripes 0.6s linear infinite;
  }

  .rider {
    position: absolute;
    top: 50%;
    z-index: 1;
    /* Raise the blade into the row's spare space, clear of the status line. */
    transform: translate(-50%, -75%);
    transition: left var(--dur-med) linear;
  }

  @keyframes stripes {
    to { background-position: 16px 0; }
  }
</style>

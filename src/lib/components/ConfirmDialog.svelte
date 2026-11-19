<!--
  The program's own yes/no question (3.0.6), opened by `confirm()` from
  stores/confirm.svelte.ts instead of the Windows message box. A rusted plate
  over a dimmed window: in Foundry steel and rust, in Simple the theme's flat
  panel (simple.css flattens .plate and .btn). Enter answers yes, Esc no.
-->
<script lang="ts">
  import { t } from '../i18n/index.svelte'
  import { rustStyle, seedOf } from '../rust'
  import { confirmState } from '../stores/confirm.svelte'

  const q = $derived(confirmState.current)
  let box = $state<HTMLDivElement>()

  function focusYes(node: HTMLButtonElement): void {
    requestAnimationFrame(() => node.focus())
  }

  /** While a question is open the tool under it hears no keys: Esc answers
      no, Enter and Tab work on the keys of the question itself. */
  function onKey(e: KeyboardEvent): void {
    if (!q) return
    if (e.key === 'Escape') {
      e.preventDefault()
      e.stopImmediatePropagation()
      q.resolve(false)
    } else if (!(e.target instanceof Node && box?.contains(e.target))) {
      e.preventDefault()
      e.stopImmediatePropagation()
    }
  }
</script>

<svelte:window onkeydowncapture={onKey} />

{#if q}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="scrim" onclick={() => q.resolve(false)}>
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div
      bind:this={box}
      class="box plate rusted"
      role="alertdialog"
      tabindex="-1"
      aria-modal="true"
      aria-labelledby="confirm-title"
      aria-describedby="confirm-text"
      style={rustStyle(seedOf('confirm-dialog'))}
      onclick={(e) => e.stopPropagation()}
    >
      <h3 id="confirm-title" class="stamp">{q.title ?? 'morytools'}</h3>
      <div class="body">
        <span class="lamp" class:lit={q.kind === 'warning'} aria-hidden="true">!</span>
        <p id="confirm-text">{q.message}</p>
      </div>
      <div class="actions">
        <button class="btn" onclick={() => q.resolve(false)}>{q.cancelLabel ?? t('action.cancel')}</button>
        <button class="btn primary" use:focusYes onclick={() => q.resolve(true)}>{q.okLabel ?? t('action.ok')}</button>
      </div>
    </div>
  </div>
{/if}

<style>
  .scrim {
    position: fixed;
    inset: 0;
    z-index: 1000;
    display: grid;
    place-items: center;
    background: var(--scrim-1);
  }

  .box {
    display: grid;
    gap: 10px;
    width: min(440px, calc(100% - 48px));
    padding: 18px 22px 16px;
    box-shadow: var(--raised), 4px 6px 0 rgb(0 0 0 / 0.4);
  }

  h3 {
    margin: 0;
  }

  .body {
    display: grid;
    grid-template-columns: auto 1fr;
    align-items: start;
    gap: 12px;
  }

  .body p {
    margin: 0;
    padding-top: 3px;
    color: var(--ink-plate);
    font-weight: 700;
    text-shadow: var(--stamp-shadow);
    overflow-wrap: anywhere;
    user-select: text;
  }

  /* A warning lamp: unlit grey, lit hazard yellow when work may be lost. */
  .lamp {
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    background: var(--steel-2);
    box-shadow: var(--sunken);
    color: var(--steel-0);
    font-weight: 700;
  }

  .lamp.lit {
    background: var(--hazard);
    box-shadow: inset 1px 1px 0 rgb(255 255 255 / 0.45), inset -1px -1px 0 rgb(0 0 0 / 0.35), 0 0 0 1px var(--steel-0);
    color: var(--hazard-ink);
  }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 4px;
  }
</style>

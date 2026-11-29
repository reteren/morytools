<!--
  The update window (D-100): the installer's plate inside the app. The icon in
  its socket, a readout with the version now and the version coming, what is
  new in a well, and the keys. While the installer downloads the saw cuts the
  slot (JobProgress). It covers the page but not the title bar: a long download
  can be minimized. Foundry or Simple through the same classes as everything.
-->
<script lang="ts">
  import { tick } from 'svelte'

  import appIcon from '../../assets/app-icon.png'
  import { formatBytes } from '../format'
  import { errorText, t } from '../i18n/index.svelte'
  import { rustStyle, seedOf } from '../rust'
  import { confirmState } from '../stores/confirm.svelte'
  import { cancelUpdate, installUpdate, laterUpdate, updates } from '../stores/updates.svelte'
  import JobProgress from './JobProgress.svelte'

  // A question about unsaved work is about the tab under this window.
  const shown = $derived(updates.open && !!updates.info && !confirmState.current)
  let box = $state<HTMLDivElement>()

  /** Release notes are plain text; a line starting with "-" or "*" is an item. */
  const notes = $derived(
    (updates.info?.notes ?? '')
      .split('\n')
      .map((line) => line.trim())
      .filter(Boolean)
      .map((line) => {
        const item = /^[-*•]\s+(.*)$/.exec(line)
        return { item: !!item, text: item?.[1] ?? line.replace(/^#+\s*/, '') }
      }),
  )

  const FOCUSABLE = 'button:not(:disabled), [tabindex="0"]'

  // Opened, or the keys changed under the focus: the main one that can be pressed takes it.
  $effect(() => {
    void updates.stage
    if (!shown) return
    void tick().then(() => {
      const main = box?.querySelector<HTMLElement>('.btn.primary:not(:disabled)') ?? box?.querySelector<HTMLElement>('button:not(:disabled)')
      ;(main ?? box)?.focus()
    })
  })

  /** The screen under it hears no keys; Tab goes round inside. */
  function onKey(e: KeyboardEvent): void {
    if (!shown || !box) return
    if (e.key === 'Escape') {
      e.preventDefault()
      e.stopImmediatePropagation()
      laterUpdate()
      return
    }
    if (e.key === 'Tab') {
      const all = [...box.querySelectorAll<HTMLElement>(FOCUSABLE)]
      const at = all.indexOf(document.activeElement as HTMLElement)
      const next = all[(at + (e.shiftKey ? all.length - 1 : 1) + (at < 0 && e.shiftKey ? 1 : 0)) % all.length]
      e.preventDefault()
      e.stopImmediatePropagation()
      next?.focus()
      return
    }
    if (!(e.target instanceof Node && box.contains(e.target))) {
      e.preventDefault()
      e.stopImmediatePropagation()
    } else {
      // Enter, Space and the arrows of the notes work; the app's own keys do not.
      e.stopPropagation()
    }
  }
</script>

<svelte:window onkeydowncapture={onKey} />

{#if shown && updates.info}
  {@const info = updates.info}
  <div class="scrim">
    <div
      bind:this={box}
      class="box plate rusted"
      role="dialog"
      tabindex="-1"
      aria-modal="true"
      aria-labelledby="update-title"
      style={rustStyle(seedOf('update-window'))}
    >
      <section class="hero">
        <div class="socket well">
          <img src={appIcon} alt="" width="48" height="48" draggable="false" />
        </div>
        <div class="title">
          <h2 id="update-title" class="maker">{t('update.title')}</h2>
          <p class="readout well">
            <span class="led on" class:hot={updates.stage !== 'offer'} aria-hidden="true"></span>
            <span class="sr">{t('update.versions', { from: info.current, to: info.version })}</span>
            <span class="from" aria-hidden="true">{info.current}</span>
            <svg class="arrow" viewBox="0 0 11 7" aria-hidden="true"><path d="M0 3h7v-1h-1v-1h-1v-1h2v1h1v1h1v1h1v1h-1v1h-1v1h-1v1h-2v-1h1v-1h1v-1h-7z" /></svg>
            <span class="to" aria-hidden="true">{info.version}</span>
          </p>
        </div>
      </section>

      {#if notes.length > 0}
        <section class="news">
          <h3 class="stamp">{t('update.notes')}</h3>
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <div class="notes well" tabindex="0" role="region" aria-label={t('update.notes')}>
            {#each notes as line, i (i)}
              <p class:item={line.item}>{line.text}</p>
            {/each}
          </div>
        </section>
      {/if}

      {#if updates.error}
        <p class="note" role="alert"><span class="led hot on" aria-hidden="true"></span><span class="error-text">{errorText(updates.error)}</span></p>
      {:else if !info.installed}
        <p class="note"><span class="led hot on" aria-hidden="true"></span>{t('error.updateNotInstalled')}</p>
      {:else if updates.stage === 'offer'}
        <p class="how">{t('update.how')}</p>
      {/if}

      {#if updates.stage === 'offer'}
        <div class="actions">
          {#if info.size && info.installed}<span class="size">{t('update.size', { size: formatBytes(info.size) })}</span>{/if}
          <button class="btn" class:primary={!info.installed} onclick={laterUpdate}>{t(info.installed ? 'update.later' : 'update.close')}</button>
          {#if info.installed}
            <button class="btn primary go" onclick={() => void installUpdate()}>{t('update.install')}</button>
          {/if}
        </div>
      {:else}
        <div class="working">
          <JobProgress
            fileName="morytools"
            fraction={updates.stage === 'starting' ? 1 : updates.progress > 0 || info.size ? updates.progress : Number.NaN}
            cancelling={updates.cancelling}
            onCancel={updates.stage === 'downloading' ? cancelUpdate : undefined}
            label={updates.stage === 'starting' ? t('update.starting') : t('update.downloading', { version: info.version })}
          />
        </div>
      {/if}
    </div>
  </div>
{/if}

<style>
  /* Under the title bar (28 px), below a question (ConfirmDialog, 1000). */
  .scrim {
    position: fixed;
    inset: 28px 0 0;
    z-index: 990;
    display: grid;
    place-items: center;
    background: var(--scrim-1);
  }

  .box {
    display: flex;
    flex-direction: column;
    gap: 14px;
    width: min(520px, calc(100% - 48px));
    max-height: calc(100% - 48px);
    padding: 22px 26px 20px;
    box-shadow: var(--raised), 4px 6px 0 rgb(0 0 0 / 0.4);
    animation: plate-drop 180ms var(--ease-clunk);
  }

  .box:focus {
    outline: none;
  }

  @keyframes plate-drop {
    from {
      transform: translateY(-10px);
    }
  }

  .hero {
    display: flex;
    flex: none;
    align-items: center;
    gap: 16px;
  }

  /* The icon sits in a socket cut into the plate (as in the installer). */
  .socket {
    display: grid;
    flex: none;
    place-items: center;
    width: 72px;
    height: 72px;
  }

  .title {
    display: grid;
    gap: 8px;
    min-width: 0;
  }

  .maker {
    margin: 0;
    font-family: var(--font-stamp);
    font-size: var(--fs-xl);
    font-weight: 700;
    line-height: 1.15;
    letter-spacing: 0.06em;
    color: var(--ink-plate);
    text-shadow: var(--stamp-shadow);
    text-wrap: balance;
  }

  .readout {
    display: inline-flex;
    align-items: center;
    gap: 9px;
    justify-self: start;
    margin: 0;
    padding: 4px 10px 4px 8px;
    font-family: var(--font-mono);
    font-size: var(--fs-md);
    font-variant-numeric: tabular-nums;
    letter-spacing: 0.06em;
  }

  .from {
    color: var(--lcd-dim);
  }

  .to {
    color: var(--hazard);
  }

  .arrow {
    width: 11px;
    height: 7px;
    fill: var(--lcd-dim);
    shape-rendering: crispEdges;
  }

  /* Read out instead of "3.3.8 3.3.9". */
  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }

  .news {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-height: 0;
  }

  .news h3 {
    flex: none;
    margin: 4px 0 0;
  }

  .notes {
    display: grid;
    align-content: start;
    gap: 6px;
    min-height: 64px;
    max-height: 220px;
    padding: 10px 14px;
    overflow-y: auto;
    font-size: var(--fs-md);
    line-height: 1.45;
    overflow-wrap: anywhere;
    user-select: text;
  }

  .notes p {
    margin: 0;
  }

  .notes .item {
    position: relative;
    padding-inline-start: 14px;
  }

  .notes .item::before {
    content: '';
    position: absolute;
    inset: 0.55em auto auto 2px;
    width: 4px;
    height: 4px;
    background: var(--hazard);
  }

  .how,
  .note {
    margin: 0;
    font-size: var(--fs-md);
    line-height: 1.4;
  }

  .how {
    color: var(--ink-plate);
  }

  .note {
    display: grid;
    grid-template-columns: auto 1fr;
    align-items: baseline;
    gap: 9px;
  }

  .actions {
    display: flex;
    flex: none;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
  }

  .size {
    margin-inline-end: auto;
    font-family: var(--font-mono);
    font-size: var(--fs-sm);
    font-variant-numeric: tabular-nums;
    color: var(--ink-plate);
  }

  .working {
    flex: none;
    padding-top: 2px;
  }

  @media (prefers-reduced-motion: reduce) {
    .box {
      animation: none;
    }
  }

  :global(:root[data-design='simple']) .box {
    animation: none;
  }

  :global(:root[data-design='simple']) .maker {
    letter-spacing: normal;
    text-shadow: none;
  }
</style>

<!--
  The window's own frame (D-047), and since 2.0.9 the top girder of the
  window frame itself: the name and the window buttons sit on the girder's
  web, with a few rivets between them. The system title bar is off
  (`decorations: false`), so this strip drags the window, toggles maximize on
  double-click (both through `data-tauri-drag-region`, which keeps Windows
  Snap) and carries the window buttons.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { getCurrentWindow } from '@tauri-apps/api/window'

  import appIcon from '../../assets/app-icon.png'
  import { t } from '../i18n/index.svelte'
  import { navigate } from '../stores/app.svelte'

  const win = getCurrentWindow()
  let maximized = $state(false)

  onMount(() => {
    let disposed = false
    let unlisten: (() => void) | undefined
    const sync = async () => {
      const m = await win.isMaximized()
      if (!disposed) maximized = m
    }
    void sync()
    void win.onResized(() => void sync()).then((fn) => {
      if (disposed) fn()
      else unlisten = fn
    })
    return () => {
      disposed = true
      unlisten?.()
    }
  })
</script>

<header class="titlebar" data-tauri-drag-region>
  <span class="rv" aria-hidden="true"></span>
  <img class="icon" src={appIcon} alt="" width="16" height="16" draggable="false" />
  <span class="name">{t('app.name')}</span>
  <span class="rv" aria-hidden="true"></span>

  <div class="buttons">
    <button
      class="tb-btn"
      onclick={() => navigate({ name: 'settings' })}
      title="Ctrl+,"
      aria-label={t('nav.settings')}
    >
      <svg viewBox="0 0 10 10" aria-hidden="true">
        <path d="M4 0h2v2h-2zM4 8h2v2h-2zM0 4h2v2h-2zM8 4h2v2h-2zM1 1h2v2h-2zM7 1h2v2h-2zM1 7h2v2h-2zM7 7h2v2h-2z" />
        <path d="M3 2h4v1h1v4h-1v1h-4v-1h-1v-4h1zM4 4v2h2v-2z" fill-rule="evenodd" />
      </svg>
    </button>
    <span class="gap" aria-hidden="true"></span>
    <button class="tb-btn" onclick={() => void win.minimize()} aria-label={t('window.minimize')} title={t('window.minimize')}>
      <svg viewBox="0 0 10 10" aria-hidden="true"><path d="M2 7h6v1h-6z" /></svg>
    </button>
    <button
      class="tb-btn"
      onclick={() => void win.toggleMaximize()}
      aria-label={t(maximized ? 'window.restore' : 'window.maximize')}
      title={t(maximized ? 'window.restore' : 'window.maximize')}
    >
      {#if maximized}
        <svg viewBox="0 0 10 10" aria-hidden="true">
          <path d="M3 1h6v6h-2v-1h1v-4h-4v1h-1z" />
          <path d="M1 3h6v6h-6zM2 5v3h4v-3z" fill-rule="evenodd" />
        </svg>
      {:else}
        <svg viewBox="0 0 10 10" aria-hidden="true"><path d="M1 1h8v8h-8zM2 3v5h6v-5z" fill-rule="evenodd" /></svg>
      {/if}
    </button>
    <button class="tb-btn close" onclick={() => void win.close()} aria-label={t('window.close')} title={t('window.close')}>
      <svg viewBox="0 0 10 10" aria-hidden="true">
        <path d="M1 1h2v1h1v1h2v-1h1v-1h2v2h-1v1h-1v2h1v1h1v2h-2v-1h-1v-1h-2v1h-1v1h-2v-2h1v-1h1v-2h-1v-1h-1z" />
      </svg>
    </button>
  </div>
  <span class="rv" aria-hidden="true"></span>
</header>

<style>
  .titlebar {
    flex: none;
    display: flex;
    align-items: center;
    gap: 8px;
    height: 28px; /* 28 texels, 1 px each */
    padding: 0 6px 2px;
    background: var(--tx-frame-top) 0 0 / 384px 28px repeat-x var(--steel-3);
    user-select: none;
    -webkit-user-select: none;
  }

  /* Clicks on the label fall through to the drag region underneath. */
  .icon,
  .name,
  .rv {
    pointer-events: none;
  }

  /* A few rivets on the girder: at its ends and either side of the name. */
  .rv {
    flex: none;
    width: var(--rivet);
    height: var(--rivet);
    background: var(--tx-rivet) 0 0 / 100% 100%;
  }

  .icon {
    width: 16px;
    height: 16px;
  }

  .name {
    font-family: var(--font-ui);
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.18em;
    text-transform: uppercase;
    color: var(--ink-plate);
    text-shadow: 0 1px 0 var(--ink-emboss);
  }

  .buttons {
    margin-inline-start: auto;
    display: flex;
    align-items: center;
    gap: 2px;
  }

  .gap {
    width: 6px;
  }

  .tb-btn {
    display: grid;
    place-items: center;
    width: 16px;
    height: 16px;
    padding: 0;
    border: 0;
    border-radius: 0;
    background: var(--steel-3);
    color: var(--ink-plate);
    box-shadow:
      inset 1px 1px 0 var(--steel-5),
      inset -1px -1px 0 var(--steel-1),
      0 0 0 1px var(--steel-0);
    cursor: default;
  }

  .tb-btn svg {
    width: 10px;
    height: 10px;
    fill: currentColor;
    shape-rendering: crispEdges;
  }

  /* Keys light and heat in two hard steps, never a soft fade; the press
     itself (below) is instant, a key does not ease down. */
  .tb-btn {
    transition: background-color var(--dur-fast) steps(2);
  }

  .tb-btn:active {
    transition: none;
  }

  .tb-btn:hover {
    background: var(--steel-4);
  }

  .tb-btn:active {
    background: var(--steel-2);
    box-shadow:
      inset 1px 1px 0 var(--steel-0),
      inset -1px -1px 0 var(--steel-4),
      0 0 0 1px var(--steel-0);
  }

  .tb-btn:active svg {
    transform: translate(1px, 1px);
  }

  .tb-btn.close:hover {
    background: var(--rust-2);
    color: var(--steel-5);
  }

  .tb-btn.close:active {
    background: var(--rust-1);
  }

  .tb-btn:focus-visible {
    outline: 1px solid var(--hazard);
    outline-offset: 1px;
  }
</style>

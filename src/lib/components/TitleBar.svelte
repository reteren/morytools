<!--
  The window's own frame (D-047), and since 2.0.9 the top girder of the
  window frame itself: the name and the window buttons sit on the girder's
  web, with a few rivets between them. The system title bar is off
  (`decorations: false`), so this strip drags the window (through
  `data-tauri-drag-region`) and carries the window buttons. Since 2.2.2 the
  window has one fixed size (the design is drawn for it), so there is no
  maximize button and the window cannot be resized.
-->
<script lang="ts">
  import { getCurrentWindow } from '@tauri-apps/api/window'

  import appIcon from '../../assets/app-icon.png'
  import { t } from '../i18n/index.svelte'
  import { navigate } from '../stores/app.svelte'

  const win = getCurrentWindow()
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
    height: 28px; /* 14 texels × 2 px */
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
    gap: 4px;
  }

  .gap {
    width: 6px;
  }

  /* The window buttons are lamps (2.2.9, author: style them like the yellow
     indicator, lit, and going out while pressed): the same hazard-yellow
     glass as `.led.on`, in a dark socket, glowing a little onto the girder.
     The glyph is printed on the glass. Under the pointer the lamp burns
     hotter; held down it goes out (a dark lens) and comes back on release,
     instantly, a lamp does not fade. The close lamp burns orange under the
     pointer: a warning. */
  .tb-btn {
    display: grid;
    place-items: center;
    width: 18px;
    height: 18px;
    padding: 0;
    border: 0;
    border-radius: 0;
    background: radial-gradient(circle at 38% 32%, var(--spark-core) 0 2px, var(--hazard) 5px, #b88a12 100%);
    color: var(--hazard-ink);
    box-shadow:
      inset 1px 1px 0 color-mix(in srgb, var(--spark-core) 60%, transparent),
      inset -1px -1px 0 #8a6408,
      0 0 0 1px var(--steel-0),
      0 0 6px color-mix(in srgb, var(--hazard) 55%, transparent);
    cursor: default;
  }

  .tb-btn svg {
    width: 10px;
    height: 10px;
    fill: currentColor;
    shape-rendering: crispEdges;
  }

  .tb-btn:hover {
    background: radial-gradient(circle at 38% 32%, var(--spark-core) 0 4px, var(--hazard) 7px, #c99a16 100%);
    box-shadow:
      inset 1px 1px 0 var(--spark-core),
      inset -1px -1px 0 #8a6408,
      0 0 0 1px var(--steel-0),
      0 0 9px color-mix(in srgb, var(--hazard) 75%, transparent);
  }

  .tb-btn.close:hover {
    background: radial-gradient(circle at 38% 32%, var(--spark-core) 0 3px, var(--hot) 7px, var(--rust-2) 100%);
    box-shadow:
      inset 1px 1px 0 color-mix(in srgb, var(--spark-core) 70%, transparent),
      inset -1px -1px 0 var(--rust-1),
      0 0 0 1px var(--steel-0),
      0 0 9px color-mix(in srgb, var(--hot) 75%, transparent);
  }

  /* Held down: the lamp is out. */
  .tb-btn:active,
  .tb-btn.close:active {
    background: radial-gradient(circle at 38% 32%, #4a4332 0 2px, var(--well-0) 6px, var(--well-0) 100%);
    color: color-mix(in srgb, var(--hazard) 35%, var(--well-0));
    box-shadow:
      inset 1px 1px 0 var(--steel-0),
      inset -1px -1px 0 var(--well-2),
      0 0 0 1px var(--steel-0);
  }

  .tb-btn:active svg {
    transform: translate(1px, 1px);
  }

  .tb-btn:focus-visible {
    outline: 1px solid var(--hazard);
    outline-offset: 1px;
  }
</style>

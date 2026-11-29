<!--
  The installer window (D-091): the app's own frame round one rusted plate.
  The title girder with its lamps on top (as TitleBar.svelte), the tube
  frame round the rest (as App.svelte); on the plate the icon in a socket,
  the name stamped into the steel and a readout with the version. Below them
  the folder and Install; while the NSIS installer works silently, the saw
  cuts the slot (JobProgress); when it is done, INSTALLED is stamped in.

  Started by the app to update itself (D-100) it asks nothing: the saw runs at
  once, UPDATED is stamped in and the new version opens.
-->
<script lang="ts">
  import { onMount } from 'svelte'

  import appIcon from '../src/assets/app-icon.png'
  import JobProgress from '../src/lib/components/JobProgress.svelte'
  import { setLanguage, t } from '../src/lib/i18n/index.svelte'
  import { rustStyle, seedOf } from '../src/lib/rust'
  import { ask, onEvent, tell, type SetupInfo } from './bridge'

  let info = $state<SetupInfo | null>(null)
  let stage = $state<'ready' | 'installing' | 'done' | 'error'>('ready')
  let fraction = $state(0)
  let error = $state('')
  let desktop = $state(true)

  // Nothing is installed yet, so no setting: the Windows display language.
  // An update comes with the app's own (below).
  setLanguage('system')
  /** UPDATED stays readable this long before the new version opens. */
  const READ_UPDATED_MS = 1100

  onMount(() => {
    const off = onEvent((e) => {
      if (e.progress !== undefined) fraction = e.progress ?? Number.NaN
      if (e.done) {
        fraction = 1
        // The saw reaches the end of the slot before the stamp comes down.
        setTimeout(() => {
          stage = 'done'
          if (info?.update) setTimeout(launch, READ_UPDATED_MS)
        }, 450)
      }
      if (e.error) {
        error = e.error
        stage = 'error'
      }
    })
    void ask<SetupInfo>('info').then((i) => {
      take(i)
      if (i.lang) setLanguage(i.lang)
      if (i.update) install()
      // Shown once painted: no white window first.
      requestAnimationFrame(() => requestAnimationFrame(() => tell('ready')))
    })
    return off
  })

  function take(i: SetupInfo): void {
    info = i
    desktop = i.desktop
  }

  async function browse(): Promise<void> {
    const i = await ask<SetupInfo | null>('browse', { dir: info?.dir ?? '' })
    if (i) take(i)
  }

  function install(): void {
    if (!info || info.newer || !info.packaged || stage === 'installing') return
    stage = 'installing'
    fraction = 0
    error = ''
    tell('install', { dir: info.dir, desktop })
  }

  function launch(): void {
    if (info) tell('launch', { dir: info.dir })
  }

  /** An update has no folder to choose: it just tries again. */
  function retry(): void {
    stage = 'ready'
    if (info?.update) install()
  }

  function errorText(e: string): string {
    if (e === 'noPayload') return t('setup.noPayload')
    const code = /^code (-?\d+)$/.exec(e)?.[1]
    return code ? t('setup.failed', { code }) : e
  }

  const action = $derived(!info?.installed ? 'setup.install' : info.installed === info.version ? 'setup.reinstall' : 'setup.update')

  const title = $derived(info?.update ? 'setup.updateTitle' : 'setup.title')

  function onKey(e: KeyboardEvent): void {
    if (e.key === 'Enter' && stage === 'ready') install()
    else if (e.key === 'Enter' && stage === 'done') launch()
    else if (e.key === 'Escape' && stage !== 'installing') tell('close')
    else return
    e.preventDefault()
  }

  /** The title girder drags the window; its lamps do not. */
  function grab(e: PointerEvent): void {
    if (e.button === 0 && !(e.target as Element).closest('button')) tell('drag')
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="setup">
  <header class="titlebar" role="toolbar" aria-label={t('app.name')} tabindex="-1" onpointerdown={grab}>
    <span class="rv" aria-hidden="true"></span>
    <img class="icon" src={appIcon} alt="" width="16" height="16" draggable="false" />
    <span class="name">{t('app.name')}</span>
    <span class="rv" aria-hidden="true"></span>
    <span class="name dim">{t(title)}</span>
    <div class="buttons">
      <button class="tb-btn" onclick={() => tell('minimize')} aria-label={t('window.minimize')} title={t('window.minimize')}>
        <svg viewBox="0 0 10 10" aria-hidden="true"><path d="M2 7h6v1h-6z" /></svg>
      </button>
      <button
        class="tb-btn close"
        disabled={stage === 'installing'}
        onclick={() => tell('close')}
        aria-label={t('window.close')}
        title={t('window.close')}
      >
        <svg viewBox="0 0 10 10" aria-hidden="true">
          <path d="M1 1h2v1h1v1h2v-1h1v-1h2v2h-1v1h-1v2h1v1h1v2h-2v-1h-1v-1h-2v1h-1v1h-2v-2h1v-1h1v-2h-1v-1h-1z" />
        </svg>
      </button>
    </div>
    <span class="rv" aria-hidden="true"></span>
  </header>

  <div class="framed">
    <div class="beam-v frame" aria-hidden="true"></div>
    <main class="plate rusted" class:thud={stage === 'done'} style={rustStyle(seedOf('setup'))}>
      <section class="hero">
        <div class="socket well">
          <img src={appIcon} alt="" width="48" height="48" draggable="false" />
        </div>
        <div class="title">
          <h1 class="maker">{t('app.name')}</h1>
          <p class="readout well">
            <span class="led on" class:hot={stage === 'installing'} aria-hidden="true"></span>
            <span class="what">{t(title)}</span>
            {#if info}<span class="ver">v{info.version}</span>{/if}
          </p>
        </div>
      </section>

      <section class="body">
        {#if !info}
          <!-- The window shows once this is filled in. -->
        {:else if stage === 'ready'}
          <div class="field-row">
            <span class="stamp">{t('setup.installTo')}</span>
            <div class="path">
              <input class="field" readonly value={info.dir} title={info.dir} />
              <button class="btn" onclick={() => void browse()}>{t('setup.browse')}</button>
            </div>
          </div>
          <label class="check"><input type="checkbox" bind:checked={desktop} /> {t('setup.desktop')}</label>
          <div class="notes">
            {#if !info.packaged}
              <p class="note"><span class="led hot on" aria-hidden="true"></span>{t('setup.noPayload')}</p>
            {:else if info.newer}
              <p class="note"><span class="led hot on" aria-hidden="true"></span>{t('setup.newerNote', { version: info.installed ?? '' })}</p>
            {:else if info.installed === info.version}
              <p class="note"><span class="led on" aria-hidden="true"></span>{t('setup.sameNote')}</p>
            {:else if info.installed}
              <p class="note"><span class="led on" aria-hidden="true"></span>{t('setup.updateNote', { version: info.installed })}</p>
            {/if}
            {#if info.running}
              <p class="note"><span class="led hot on" aria-hidden="true"></span>{t('setup.running')}</p>
            {/if}
          </div>
          <div class="actions">
            <span class="vent" aria-hidden="true"></span>
            <button class="btn primary go" disabled={info.newer || !info.packaged} onclick={install}>{t(action)}</button>
          </div>
        {:else if stage === 'installing'}
          <div class="working">
            <JobProgress fileName={t('app.name')} {fraction} cancelling={false} label={t(info.update ? 'setup.updating' : 'setup.installing', { version: info.version })} />
          </div>
        {:else if stage === 'done'}
          <div class="done">
            <p class="stamped" aria-live="polite">{t(info.update ? 'setup.updated' : 'setup.done')}</p>
            <p class="where" title={info.dir}>{info.dir}</p>
          </div>
          {#if !info.update}
            <div class="actions">
              <span class="vent" aria-hidden="true"></span>
              <button class="btn" onclick={() => tell('close')}>{t('setup.close')}</button>
              <button class="btn primary go" onclick={launch}>{t('setup.launch')}</button>
            </div>
          {/if}
        {:else}
          <p class="note failed" role="alert"><span class="led hot on" aria-hidden="true"></span><span class="error-text">{errorText(error)}</span></p>
          <div class="actions">
            <span class="vent" aria-hidden="true"></span>
            <button class="btn" onclick={() => tell('close')}>{t('setup.close')}</button>
            <button class="btn primary go" onclick={retry}>{t('setup.retry')}</button>
          </div>
        {/if}
      </section>
    </main>
    <div class="beam-v frame right" aria-hidden="true"></div>
  </div>
  <div class="beam-h frame" aria-hidden="true"></div>
</div>

<style>
  :global(html),
  :global(body),
  :global(#app) {
    height: 100%;
    margin: 0;
    overflow: hidden;
  }

  .setup {
    display: flex;
    flex-direction: column;
    height: 100%;
    background: var(--steel-1);
    user-select: none;
  }

  /* ---- the title girder (as TitleBar.svelte) ---------------------------- */

  .titlebar {
    flex: none;
    display: flex;
    align-items: center;
    gap: 8px;
    height: 28px;
    padding: 0 6px 2px;
    background: var(--tx-frame-top) 0 0 / 384px 28px repeat-x var(--steel-3);
  }

  .icon,
  .name,
  .rv {
    pointer-events: none;
  }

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
    font-size: var(--fs-xs);
    font-weight: 700;
    letter-spacing: 0.18em;
    text-transform: uppercase;
    color: var(--ink-plate);
    text-shadow: 0 1px 0 var(--ink-emboss);
  }

  .name.dim {
    opacity: 0.7;
  }

  .buttons {
    margin-inline-start: auto;
    display: flex;
    align-items: center;
    gap: 4px;
  }

  /* The window lamps of TitleBar.svelte: lit hazard glass, out while held. */
  .tb-btn {
    display: grid;
    place-items: center;
    width: 18px;
    height: 18px;
    padding: 0;
    border: 0;
    border-radius: 0;
    background: radial-gradient(circle at 38% 32%, var(--hazard) 0 5px, #b88a12 100%);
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

  .tb-btn:hover:not(:disabled) {
    background: radial-gradient(circle at 38% 32%, var(--hazard) 0 7px, #c99a16 100%);
  }

  .tb-btn.close:hover:not(:disabled) {
    background: radial-gradient(circle at 38% 32%, var(--hot) 0 7px, var(--rust-2) 100%);
  }

  .tb-btn:active:not(:disabled),
  .tb-btn:disabled {
    background: radial-gradient(circle at 38% 32%, #4a4332 0 2px, var(--well-0) 6px, var(--well-0) 100%);
    color: color-mix(in srgb, var(--hazard) 35%, var(--well-0));
    box-shadow:
      inset 1px 1px 0 var(--steel-0),
      inset -1px -1px 0 var(--well-2),
      0 0 0 1px var(--steel-0);
  }

  /* ---- the tube frame (as App.svelte) ----------------------------------- */

  .framed {
    display: flex;
    flex: 1;
    min-height: 0;
  }

  .beam-v.frame,
  .beam-h.frame {
    background: var(--tx-frame) left bottom / 5120px 2852px no-repeat, var(--steel-2);
  }

  .beam-v.frame {
    width: var(--frame);
    background-position: left bottom calc(-1 * var(--frame));
  }

  .beam-v.frame.right {
    background-position: right bottom calc(-1 * var(--frame));
  }

  .beam-h.frame {
    position: relative;
    height: var(--frame);
    background-position: left bottom;
  }

  .beam-h.frame::after {
    content: '';
    position: absolute;
    inset: 0 0 0 auto;
    width: 360px;
    background: var(--tx-frame) right bottom / 5120px 2852px no-repeat;
    mask-image: linear-gradient(to right, transparent, #000 220px);
  }

  /* ---- the plate -------------------------------------------------------- */

  main {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-width: 0;
    padding: 26px 34px 24px;
  }

  .hero {
    display: flex;
    align-items: center;
    gap: 18px;
    margin-bottom: 26px;
  }

  /* The icon sits in a socket cut into the plate. */
  .socket {
    display: grid;
    place-items: center;
    flex: none;
    width: 72px;
    height: 72px;
  }

  .title {
    display: grid;
    gap: 8px;
    min-width: 0;
  }

  /* The maker's name, struck deep into the steel. */
  .maker {
    margin: 0;
    font-family: var(--font-stamp);
    font-size: 30px;
    font-weight: 700;
    line-height: 1;
    letter-spacing: 0.22em;
    text-transform: uppercase;
    color: var(--ink-plate);
    text-shadow: var(--stamp-shadow), 0 -1px 0 color-mix(in srgb, var(--steel-0) 55%, transparent);
  }

  .readout {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    justify-self: start;
    margin: 0;
    padding: 4px 10px 4px 8px;
    font-family: var(--font-mono);
    font-size: var(--fs-sm);
    letter-spacing: 0.08em;
    text-transform: uppercase;
  }

  .readout .what {
    color: var(--lcd-dim);
  }

  .readout .ver {
    color: var(--hazard);
    animation: readout 240ms steps(8, end);
  }

  .body {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-height: 0;
  }

  .field-row {
    display: grid;
    gap: 6px;
  }

  .path {
    display: flex;
    gap: 8px;
  }

  .path .field {
    flex: 1;
    min-width: 0;
    font-family: var(--font-mono);
    font-size: var(--fs-sm);
    text-overflow: ellipsis;
  }

  label.check {
    display: flex;
    align-items: center;
    gap: 8px;
    justify-self: start;
    font-size: var(--fs-md);
  }

  .notes {
    display: grid;
    gap: 6px;
  }

  .note {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0;
    font-size: var(--fs-sm);
  }

  .note .led {
    flex: none;
  }

  .actions {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 10px;
    margin-top: auto;
  }

  .actions .btn {
    height: 40px;
    min-width: 112px;
  }

  /* Holes punched in the plate (as in Settings): whole holes only. */
  .vent {
    flex: none;
    width: 112px;
    height: 32px;
    margin-inline-end: auto;
    opacity: 0.85;
  }

  /* The big yellow key. */
  .go {
    min-width: 176px;
    height: 40px;
    font-size: var(--fs-lg);
    letter-spacing: var(--track-stamp);
    text-transform: uppercase;
  }

  .working {
    margin-block: auto;
    padding-bottom: 12px;
  }

  .done {
    display: grid;
    justify-items: center;
    gap: 8px;
    margin-top: 6px;
  }

  /* INSTALLED, struck into the plate: it comes down hard and the plate jolts. */
  .stamped {
    margin: 0;
    padding: 6px 18px 4px;
    font-family: var(--font-stamp);
    font-size: 34px;
    font-weight: 700;
    letter-spacing: 0.28em;
    text-transform: uppercase;
    color: var(--ink-plate);
    text-shadow: var(--stamp-shadow);
    box-shadow: var(--sunken);
    animation: strike 220ms cubic-bezier(0.3, 0, 0.6, 1);
  }

  .where {
    max-width: 100%;
    margin: 0;
    overflow: hidden;
    font-family: var(--font-mono);
    font-size: var(--fs-sm);
    opacity: 0.75;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .thud {
    animation: jolt 260ms steps(6) 180ms;
  }

  @keyframes strike {
    from {
      opacity: 0;
      transform: scale(1.7);
    }
    to {
      opacity: 1;
      transform: none;
    }
  }

  @keyframes jolt {
    0%,
    100% {
      transform: none;
    }
    20% {
      transform: translate(0, 3px);
    }
    45% {
      transform: translate(-2px, -1px);
    }
    70% {
      transform: translate(1px, 1px);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .stamped,
    .thud,
    .readout .ver {
      animation: none;
    }
  }
</style>

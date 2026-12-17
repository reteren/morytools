<!--
  Settings. Changes apply immediately and are saved after a short pause.
  Sections follow docs/UX.md, "Настройки".
-->
<script lang="ts">
  import { open } from '@tauri-apps/plugin-dialog'
  import { revealItemInDir } from '@tauri-apps/plugin-opener'
  import { onMount } from 'svelte'

  import { LANGUAGE_NAMES, errorText, t } from '../lib/i18n/index.svelte'
  import PackBundle from '../lib/components/PackBundle.svelte'
  import { formatBytes } from '../lib/format'
  import { BUNDLES, bundlePacks, cancelAllPacks, downloadPacks, missingOf, packs, refreshPacks } from '../lib/stores/packs.svelte'
  import { rustStyle, seedOf } from '../lib/rust'
  import ThemeEditor from '../lib/components/ThemeEditor.svelte'
  import * as ipc from '../lib/ipc'
  import { IS_MAC } from '../lib/keys'
  import { frontendProbe } from '../lib/selftest'
  import { app, navigate, saveSettingsSoon } from '../lib/stores/app.svelte'
  import { checkNow, showUpdate, updates } from '../lib/stores/updates.svelte'
  import type { ConflictPolicy, McpClientStatus, ToolId, Win11MenuStatus } from '../lib/types'

  const DESIGNS = ['foundry', 'simple'] as const
  /** Settings → Interface size in percent; 0 (auto) is its own option (D-125). */
  const UI_SCALES = [100, 90, 80, 70, 60] as const

  const allMissing = $derived(missingOf(packs.infos.map((p) => p.id)))
  const busy = $derived(!!packs.active || packs.queue.length > 0)

  const CONFLICTS: ConflictPolicy[] = ['add-number', 'overwrite', 'ask']

  let defaultFolder = $state('')
  /** The Windows 11 short menu (Phase 12, stage B); null until asked. */
  let win11 = $state<Win11MenuStatus | null>(null)
  let win11Busy = $state(false)
  let win11Error = $state<string | null>(null)
  /** AI agents the built-in MCP server can be written into (D-074). */
  let mcpClients = $state<McpClientStatus[]>([])
  let mcpCommand = $state('')
  let mcpBusy = $state<string | null>(null)
  let mcpError = $state<string | null>(null)
  let mcpCopied = $state(false)
  onMount(async () => {
    void refreshPacks()
    defaultFolder = await ipc.defaultOutputFolder()
    win11 = await ipc.win11MenuStatus().catch(() => null)
    mcpClients = await ipc.mcpClients().catch(() => [])
    mcpCommand = await ipc.mcpCommand().catch(() => '')
  })

  let selfTest = $state<{ path: string; passed: boolean } | null>(null)
  let selfTestBusy = $state(false)
  let selfTestError = $state<string | null>(null)

  /** Settings → About: the tools on built-in pictures, one zip in Downloads (docs/MACOS.md, stage 2). */
  async function runSelfTest(): Promise<void> {
    selfTestBusy = true
    selfTestError = null
    selfTest = null
    try {
      selfTest = await ipc.runSelfTest(ipc.newJobId('self-test'), await frontendProbe())
    } catch (e) {
      selfTestError = errorText(ipc.asMoryError(e))
    } finally {
      selfTestBusy = false
    }
  }

  const fileName = (path: string): string => path.split(/[\\/]/).pop() ?? path

  /** Writes the server into one agent's config, or takes it out. */
  async function configureMcp(id: string, on: boolean): Promise<void> {
    mcpBusy = id
    mcpError = null
    try {
      mcpClients = await ipc.mcpConfigure(id, on)
    } catch (e) {
      mcpError = errorText(ipc.asMoryError(e))
    } finally {
      mcpBusy = null
    }
  }

  function mcpState(c: McpClientStatus): string {
    if (c.current) return t('settings.mcp.ready')
    if (c.configured) return t('settings.mcp.other')
    return c.installed ? t('settings.mcp.off') : t('settings.mcp.notFound')
  }

  async function copyMcpCommand(): Promise<void> {
    await navigator.clipboard.writeText(mcpCommand)
    mcpCopied = true
    setTimeout(() => (mcpCopied = false), 1500)
  }

  /** Asks Windows for administrator rights (UAC) and (un)registers the package. */
  async function toggleWin11(on: boolean): Promise<void> {
    win11Busy = true
    win11Error = null
    try {
      win11 = await ipc.setWin11Menu(on)
    } catch (e) {
      const error = ipc.asMoryError(e)
      win11Error = error.code === 'cancelled' ? t('settings.explorer.win11Refused') : errorText(error)
      win11 = await ipc.win11MenuStatus().catch(() => win11)
    } finally {
      win11Busy = false
    }
  }

  const s = $derived(app.settings)

  /** Live preview of the name template, mirroring `naming::render_template`. */
  const example = $derived.by(() => {
    const tpl = s?.output.nameTemplate.trim() || '{name}_{tool}'
    return (
      tpl
        .replaceAll('{name}', 'photo')
        .replaceAll('{tool}', 'compressed')
        .replaceAll('{w}', '1920')
        .replaceAll('{h}', '1080')
        .replaceAll('{date}', new Date().toISOString().slice(0, 10)) + '.png'
    )
  })

  // Tools that can appear in the Explorer menu today: implemented ones.
  const menuTools = $derived(app.tools.filter((tool) => tool.status !== 'planned' && tool.id !== 'editor' && tool.id !== 'text-styler' && tool.id !== 'font-maker' && tool.id !== 'downloader').map((tool) => tool.id))

  function toggleMenuTool(id: ToolId, on: boolean): void {
    if (!s) return
    s.shell.tools = on ? [...s.shell.tools.filter((t) => t !== id), id] : s.shell.tools.filter((t) => t !== id)
    saveSettingsSoon()
  }

  async function browseModels(): Promise<void> {
    if (!s) return
    const dir = await open({ directory: true, defaultPath: s.performance.upscaleModels ?? undefined })
    if (typeof dir === 'string') {
      s.performance.upscaleModels = dir
      saveSettingsSoon()
    }
  }

  async function browse(): Promise<void> {
    if (!s) return
    const dir = await open({ directory: true, defaultPath: s.output.folder ?? defaultFolder })
    if (typeof dir === 'string') {
      s.output.folder = dir
      saveSettingsSoon()
    }
  }
</script>

<div class="page">
  <header class="plate">
    <button class="btn back" onclick={() => navigate({ name: 'home' })} title="Esc">
      <span class="arrow" aria-hidden="true"></span>{t('nav.home')}
    </button>
    <h2 class="display well">{t('settings.title')}</h2>
    <span class="vent" aria-hidden="true"></span>
  </header>
  <div class="beam-h"></div>

  {#if s}
    <div class="body plate rusted rust-over" style={rustStyle(seedOf('settings'), 2)}>
      <div class="scroll">
      <div class="cabinet">
      <!-- Fixed columns (D-082): the Theme group appears at the bottom of its
           own column, under everything else there, so nothing moves. -->
      <div class="column first">
      <fieldset>
        <legend>{t('settings.output')}</legend>
        <div class="radio">
          <label>
            <input type="radio" value="folder" bind:group={s.output.location} onchange={saveSettingsSoon} />
            {t('settings.output.location.folder')}
          </label>
          <label>
            <input type="radio" value="next-to-original" bind:group={s.output.location} onchange={saveSettingsSoon} />
            {t('settings.output.location.next')}
          </label>
        </div>

        <span class="label">{t('settings.output.folder')}</span>
        <div class="inline">
          <input class="field grow" readonly value={s.output.folder ?? defaultFolder} />
          <button class="btn" onclick={browse}>{t('settings.output.browse')}</button>
          {#if s.output.folder}
            <button
              class="btn ghost"
              onclick={() => {
                if (s) s.output.folder = null
                saveSettingsSoon()
              }}>{t('settings.output.reset')}</button
            >
          {/if}
        </div>

        <label class="stack">
          <span class="label">{t('settings.output.template')}</span>
          <input class="field" bind:value={s.output.nameTemplate} oninput={saveSettingsSoon} spellcheck="false" />
          <span class="muted small">{t('settings.output.templateHelp')}</span>
          <span class="small">{t('settings.output.example', { example })}</span>
        </label>

        <label class="stack">
          <span class="label">{t('settings.output.conflict')}</span>
          <select class="field" bind:value={s.output.conflict} onchange={saveSettingsSoon}>
            {#each CONFLICTS as c (c)}
              <option value={c}>{t(`settings.output.conflict.${c}`)}</option>
            {/each}
          </select>
        </label>

        <label class="check">
          <input type="checkbox" bind:checked={s.output.openFolderAfterSaveAll} onchange={saveSettingsSoon} />
          {t('settings.output.openAfterSaveAll')}
        </label>
      </fieldset>

      <fieldset>
        <legend>{t('settings.privacy')}</legend>
        <label class="check">
          <input type="checkbox" bind:checked={s.privacy.stripMetadata} onchange={saveSettingsSoon} />
          {t('settings.privacy.strip')}
        </label>
        <label class="check">
          <input type="checkbox" bind:checked={s.privacy.allowNetwork} onchange={saveSettingsSoon} />
          {t('settings.privacy.network')}
        </label>
      </fieldset>

      <fieldset>
        <legend>{t('settings.packs')}</legend>
        <p class="muted small">{t('settings.packs.note')}</p>
        <div class="packs-all inline">
          <span class="grow small">
            {#if !packs.loaded}
              {t('pack.checking')}
            {:else if allMissing.ids.length === 0}
              {t('settings.packs.allInstalled')}
            {:else}
              {t('settings.packs.missing', { count: allMissing.ids.length, size: formatBytes(allMissing.bytes) })}
            {/if}
          </span>
          {#if busy}
            <button class="btn" onclick={cancelAllPacks}>{t('settings.packs.stop')}</button>
          {:else if allMissing.ids.length > 0}
            <button class="btn primary" onclick={() => void downloadPacks(allMissing.ids)}>
              {t('settings.packs.downloadAll', { size: formatBytes(allMissing.bytes) })}
            </button>
          {/if}
        </div>

        {#each BUNDLES.filter((b) => !packs.loaded || bundlePacks(b).length > 0) as id (id)}
          <PackBundle {id} />
          {#if id === 'upscale'}
            <span class="label">{t('settings.upscale.models')}</span>
            <div class="inline">
              <input class="field grow" readonly value={s.performance.upscaleModels ?? t('settings.upscale.none')} />
              <button class="btn" onclick={browseModels}>{t('settings.output.browse')}</button>
              {#if s.performance.upscaleModels}
                <button
                  class="btn ghost"
                  onclick={() => {
                    if (!s) return
                    s.performance.upscaleModels = null
                    saveSettingsSoon()
                  }}>{t('settings.upscale.clear')}</button
                >
              {/if}
            </div>
            <p class="muted small">{t('settings.upscale.modelsNote')}</p>
          {/if}
          <!-- How yt-dlp updates itself (3.2.2, author: move the two switches
               out of Downloader into Settings), under the pack it updates. -->
          {#if id === 'download'}
            <label class="check" title={t('settings.ytdlp.autoUpdateTip')}>
              <input type="checkbox" bind:checked={s.downloader.autoUpdate} onchange={saveSettingsSoon} />
              {t('settings.ytdlp.autoUpdate')}
            </label>
            <label class="check" title={t('settings.ytdlp.nightlyTip')}>
              <input type="checkbox" bind:checked={s.downloader.nightly} onchange={saveSettingsSoon} />
              {t('settings.ytdlp.nightly')}
            </label>
          {/if}
        {/each}
      </fieldset>
      </div>

      <div class="column look">
      <fieldset>
        <legend>{t('settings.language')}</legend>
        <select class="field" bind:value={s.general.language} onchange={saveSettingsSoon}>
          <option value="system">{t('settings.language.system')}</option>
          {#each Object.entries(LANGUAGE_NAMES) as [code, name] (code)}
            <option value={code}>{name}</option>
          {/each}
        </select>
      </fieldset>

      <fieldset>
        <legend>{t('settings.editor')}</legend>
        <label class="check">
          <input type="checkbox" bind:checked={s.editor.snapEdges} onchange={saveSettingsSoon} />
          {t('settings.editor.snapEdges')}
        </label>
        <label class="check">
          <input type="checkbox" bind:checked={s.editor.snapCenters} onchange={saveSettingsSoon} />
          {t('settings.editor.snapCenters')}
        </label>
        <p class="muted small">{t('settings.editor.snapNote')}</p>
        <label class="stack">
          <span class="label">{t('settings.editor.psdUntagged')}</span>
          <select class="field" bind:value={s.editor.psdUntagged} onchange={saveSettingsSoon}>
            <option value="srgb">sRGB</option>
            <option value="adobeRgb">Adobe RGB (1998)</option>
          </select>
        </label>
        <p class="muted small">{t('settings.editor.psdUntaggedNote')}</p>
      </fieldset>

      <fieldset>
        <legend>{t('settings.appearance')}</legend>
        <div class="stack">
          <span class="label">{t('settings.appearance.design')}</span>
          <div class="radio" role="radiogroup" aria-label={t('settings.appearance.design')}>
            {#each DESIGNS as d (d)}
              <label>
                <input type="radio" name="design" value={d} bind:group={s.appearance.design} onchange={saveSettingsSoon} />
                {t(`settings.appearance.design.${d}`)}
              </label>
            {/each}
          </div>
          <p class="muted small">{t('settings.appearance.designNote')}</p>
        </div>
        <label class="stack">
          <span class="label">{t('settings.appearance.uiScale')}</span>
          <select class="field" bind:value={s.appearance.uiScale} onchange={saveSettingsSoon}>
            <option value={0}>{t('settings.appearance.uiScale.auto')}</option>
            {#each UI_SCALES as p (p)}
              <option value={p}>{p}%</option>
            {/each}
          </select>
        </label>
        <p class="muted small">{t('settings.appearance.uiScaleNote')}</p>
        <label class="check">
          <input type="checkbox" bind:checked={s.appearance.reducedMotion} onchange={saveSettingsSoon} />
          {t('settings.appearance.reducedMotion')}
        </label>
      </fieldset>

      {#if s.appearance.design === 'simple'}
        <fieldset class="theme">
          <legend>{t('settings.theme')}</legend>
          <ThemeEditor appearance={s.appearance} onchange={saveSettingsSoon} />
        </fieldset>
      {/if}
      </div>

      <div class="column rest">
      <!-- Finder has no such menu (docs/MACOS.md, stage 6). -->
      {#if !IS_MAC}
      <fieldset>
        <legend>{t('settings.explorer')}</legend>
        <label class="check">
          <input type="checkbox" bind:checked={s.shell.contextMenu} onchange={saveSettingsSoon} />
          {t('settings.explorer.enable')}
        </label>
        {#if s.shell.contextMenu}
          <p class="muted small">{t('settings.explorer.tools')}</p>
          {#each menuTools as id (id)}
            <label class="check">
              <input type="checkbox" checked={s.shell.tools.includes(id)} onchange={(e) => toggleMenuTool(id, e.currentTarget.checked)} />
              {t(`tool.${id}.name`)}
            </label>
          {/each}
          <label class="check">
            <input type="checkbox" bind:checked={s.shell.quickProgress} onchange={saveSettingsSoon} />
            {t('settings.explorer.quickProgress')}
          </label>
          {#if win11?.supported && win11.available}
            <label class="check">
              <input
                type="checkbox"
                checked={win11.installed}
                disabled={win11Busy}
                onchange={(e) => void toggleWin11(e.currentTarget.checked)}
              />
              {t('settings.explorer.win11')}
            </label>
            <p class="muted small">{win11Busy ? t('settings.explorer.win11Busy') : t('settings.explorer.win11Note')}</p>
            {#if win11Error}<p class="error-text small">{win11Error}</p>{/if}
          {/if}
        {/if}
        <p class="muted small">
          {win11?.installed ? t('settings.explorer.noteWin11') : t('settings.explorer.note')}
        </p>
      </fieldset>
      {/if}

      <fieldset>
        <legend>{t('settings.mcp')}</legend>
        <p class="muted small">{t('settings.mcp.note')}</p>
        <div class="mcp-list">
          {#each mcpClients as c (c.id)}
            <div class="mcp-row" title={c.configPath}>
              <span class="mcp-name">{c.name}</span>
              <span class="mcp-state small" class:muted={!c.current}>{mcpState(c)}</span>
              {#if c.configured}
                <button class="btn small" disabled={mcpBusy !== null} onclick={() => void configureMcp(c.id, false)}>{t('settings.mcp.remove')}</button>
              {:else}
                <span></span>
              {/if}
              <button class="btn small" disabled={mcpBusy !== null || c.current} onclick={() => void configureMcp(c.id, true)}>
                {c.configured && !c.current ? t('settings.mcp.update') : t('settings.mcp.configure')}
              </button>
            </div>
          {/each}
        </div>
        {#if mcpError}<p class="error-text small">{mcpError}</p>{/if}
        <p class="muted small">{t('settings.mcp.restart')}</p>
        <p class="muted small">{t('settings.mcp.other.agents')}</p>
        <div class="mcp-command">
          <input class="field" readonly value={mcpCommand} aria-label={t('settings.mcp.command')} />
          <button class="btn small" onclick={() => void copyMcpCommand()}>{mcpCopied ? t('settings.mcp.copied') : t('action.copy')}</button>
        </div>
      </fieldset>

      <fieldset>
        <legend>{t('settings.updates')}</legend>
        <label class="check">
          <input type="checkbox" bind:checked={s.updates.checkOnStart} onchange={saveSettingsSoon} />
          {t('settings.updates.check')}
        </label>
        <div class="update-row">
          <button class="btn small" disabled={updates.checking} onclick={() => void checkNow()}>{t('settings.updates.now')}</button>
          <span class="small" role="status">
            {#if updates.checking}{t('settings.updates.checking')}
            {:else if updates.checkError}<span class="error-text">{errorText(updates.checkError)}</span>
            {:else if updates.info}{t('settings.updates.found', { version: updates.info.version })}
            {:else if updates.latest}{t('settings.updates.latest', { version: __APP_VERSION__ })}
            {:else if !s.privacy.allowNetwork}<span class="muted">{t('error.networkOff')}</span>{/if}
          </span>
          {#if updates.info && !updates.checking && !updates.checkError}
            <button class="btn small" onclick={showUpdate}>{t('settings.updates.show')}</button>
          {/if}
        </div>
      </fieldset>

      <fieldset>
        <legend>{t('settings.about')}</legend>
        <p class="muted">{t('settings.about.version', { version: __APP_VERSION__ })}</p>
        <p class="muted small">{t('settings.about.selfTestHint')}</p>
        <div class="update-row">
          <button class="btn small" disabled={selfTestBusy} onclick={() => void runSelfTest()}>{t('settings.about.selfTest')}</button>
          <span class="small" role="status">
            {#if selfTestBusy}{t('settings.about.selfTestRunning')}
            {:else if selfTestError}<span class="error-text">{selfTestError}</span>
            {:else if selfTest}{t(selfTest.passed ? 'settings.about.selfTestPassed' : 'settings.about.selfTestFailed', { name: fileName(selfTest.path) })}{/if}
          </span>
          {#if selfTest}
            <button class="btn small" onclick={() => selfTest && void revealItemInDir(selfTest.path).catch(() => (selfTestError = t('error.revealFile')))}>{t('settings.about.selfTestShow')}</button>
          {/if}
        </div>
      </fieldset>
      </div>
      </div>
      </div>
    </div>
  {/if}
</div>

<style>
  .mcp-list {
    display: grid;
    gap: 4px;
  }

  .mcp-row {
    display: grid;
    grid-template-columns: minmax(96px, auto) 1fr auto auto;
    align-items: center;
    gap: 8px;
  }

  .mcp-name {
    font-weight: 700;
  }

  .update-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
  }

  .mcp-command {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 6px;
  }

  .page {
    display: grid;
    grid-template-rows: auto auto 1fr;
    height: 100%;
  }

  /* Same strip as a tool's header (ToolPage.svelte). */
  header {
    display: flex;
    align-items: center;
    gap: 12px;
    height: 44px;
    padding: 0 10px;
    box-shadow: none;
  }

  .back {
    gap: 8px;
  }

  .arrow {
    width: 0;
    height: 0;
    border-block: 4px solid transparent;
    border-inline-end: 6px solid var(--ink-plate);
    filter: drop-shadow(0 1px 0 var(--ink-emboss));
  }

  /* The readout is printed onto the display once, cell by cell. */
  .display {
    animation: readout 200ms steps(10, end);
    display: inline-flex;
    align-items: center;
    height: 28px;
    min-width: 220px;
    margin: 0;
    padding: 0 12px;
    font-size: var(--fs-sm);
    font-weight: 700;
    letter-spacing: 0.06em;
    text-transform: uppercase;
  }

  @media (prefers-reduced-motion: reduce) {
    .display {
      animation: none;
    }
  }

  .vent {
    flex: 1;
    align-self: center;
    height: 16px;
    max-width: 180px;
    margin-inline-start: auto;
    opacity: 0.85;
  }

  .body {
    min-height: 0;
    box-shadow: none;
  }

  /* The scrollbar's gutter is always reserved, so a group that makes the
     page scroll does not narrow the columns. */
  .body > .scroll {
    container-type: inline-size;
    scrollbar-gutter: stable;
  }

  /* A cabinet of bolted plates in fixed columns (D-082). CSS columns
     rebalanced the whole page whenever a group appeared or grew; here each
     group stays in its column. Three columns on a wide window, centred
     (3.0.0, author: "style the settings better on a big screen"). */
  .cabinet {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0 28px;
    align-items: start;
    max-width: 1760px;
    margin: 0 auto;
    padding: 32px 40px 48px;
  }

  .column {
    min-width: 0;
  }

  /* One column: Look goes last, so its Theme group has nothing below it. */
  .column.look {
    order: 1;
  }

  @container (min-width: 908px) {
    .cabinet {
      grid-template-columns: repeat(2, minmax(0, 1fr));
      grid-template-rows: auto 1fr;
    }

    .column.first {
      grid-area: 1 / 1;
    }

    .column.rest {
      grid-area: 2 / 1;
    }

    .column.look {
      grid-area: 1 / 2 / span 2;
    }
  }

  @container (min-width: 1336px) {
    .cabinet {
      grid-template-columns: repeat(3, minmax(0, 1fr));
      grid-template-rows: auto;
    }

    .column.look {
      grid-area: 1 / 2;
    }

    .column.rest {
      grid-area: 1 / 3;
    }
  }

  /* Every group is its own plate bolted onto the sheet: a rivet in each
     corner, rust creeping in from its edges (a different crust per plate),
     a cast shadow, and its name on a dark plaque with a yellow mark. */
  .cabinet fieldset {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 10px;
    margin: 0 0 28px;
    padding: 46px 20px 20px;
    background:
      var(--tx-rivet) left 5px top 5px / var(--rivet) var(--rivet) no-repeat,
      var(--tx-rivet) right 5px top 5px / var(--rivet) var(--rivet) no-repeat,
      var(--tx-rivet) left 5px bottom 5px / var(--rivet) var(--rivet) no-repeat,
      var(--tx-rivet) right 5px bottom 5px / var(--rivet) var(--rivet) no-repeat,
      var(--group-t) var(--group-at, 0px) top / 576px 24px repeat-x,
      var(--group-b) var(--group-ab, 0px) bottom / 576px 24px repeat-x,
      var(--group-l) left var(--group-at, 0px) / 24px 576px repeat-y,
      var(--group-r) right var(--group-ab, 0px) / 24px 576px repeat-y,
      linear-gradient(rgb(20 24 30 / 0.14), rgb(20 24 30 / 0.14)),
      var(--tx-plate-2) var(--group-at, 0px) 0 / 256px 256px,
      var(--steel-3);
    box-shadow:
      var(--raised),
      3px 4px 0 rgb(0 0 0 / 0.3);
  }

  .cabinet fieldset:nth-child(3n + 1) {
    --group-t: var(--rust-2-t);
    --group-b: var(--rust-2-b);
    --group-l: var(--rust-2-l);
    --group-r: var(--rust-2-r);
  }

  .cabinet fieldset:nth-child(3n + 2) {
    --group-t: var(--rust-4-t);
    --group-b: var(--rust-4-b);
    --group-l: var(--rust-4-l);
    --group-r: var(--rust-4-r);
    --group-at: -170px;
    --group-ab: -60px;
  }

  .cabinet fieldset:nth-child(3n) {
    --group-t: var(--rust-5-t);
    --group-b: var(--rust-5-b);
    --group-l: var(--rust-5-l);
    --group-r: var(--rust-5-r);
    --group-at: -300px;
    --group-ab: -410px;
  }

  .cabinet legend {
    position: absolute;
    top: 14px;
    left: 18px;
    padding: 4px 12px 4px 20px;
    background: var(--well-0);
    box-shadow: var(--sunken), 0 1px 0 var(--steel-4);
    color: var(--lcd-text);
    text-shadow: none;
    font-size: var(--fs-xs);
  }

  .cabinet legend::before {
    content: '';
    position: absolute;
    left: 8px;
    top: 50%;
    width: 4px;
    height: 10px;
    background: var(--hazard);
    transform: translateY(-50%);
  }

  .radio {
    display: flex;
    gap: 18px;
  }

  .radio label {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .inline {
    display: flex;
    gap: 6px;
  }

  .grow {
    flex: 1;
    min-width: 0;
  }

  .packs-all {
    align-items: center;
  }

  .stack {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .check {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .small {
    margin: 0;
    font-size: var(--fs-sm);
  }

  p {
    margin: 0;
  }
  /* ---- Simple design (D-072) ---------------------------------------------- */
  /* Simple has no window frame or 10 px girder (D-081). The sheet makes up
     for them, so switching the design does not move a single group (D-082). */
  :global(:root[data-design='simple']) .body > .scroll {
    padding: 9px 32px 0;
  }

  :global(:root[data-design='simple']) .cabinet fieldset {
    background: var(--surface-2);
    border-radius: var(--r-md);
    box-shadow: inset 0 0 0 1px var(--border-1);
  }

  :global(:root[data-design='simple']) .cabinet legend {
    background: none;
    box-shadow: none;
    color: var(--text-2);
  }

  :global(:root[data-design='simple']) .cabinet legend::before {
    background: var(--accent);
  }

  :global(:root[data-design='simple']) .display {
    animation: none;
  }

  :global(:root[data-design='simple']) .arrow {
    border-inline-end-color: var(--text-1);
    filter: none;
  }
</style>

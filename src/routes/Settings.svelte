<!--
  Settings. Changes apply immediately and are saved after a short pause.
  Sections follow docs/UX.md, "Настройки".
-->
<script lang="ts">
  import { open } from '@tauri-apps/plugin-dialog'
  import { onMount } from 'svelte'

  import { LANGUAGE_NAMES, errorText, t } from '../lib/i18n/index.svelte'
  import PackCard from '../lib/components/PackCard.svelte'
  import { rustStyle, seedOf } from '../lib/rust'
  import ThemeEditor from '../lib/components/ThemeEditor.svelte'
  import * as ipc from '../lib/ipc'
  import { app, navigate, saveSettingsSoon } from '../lib/stores/app.svelte'
  import type { ConflictPolicy, ToolId, Win11MenuStatus } from '../lib/types'

  const DESIGNS = ['foundry', 'simple'] as const

  const CONFLICTS: ConflictPolicy[] = ['add-number', 'overwrite', 'ask']

  let defaultFolder = $state('')
  /** The Windows 11 short menu (Phase 12, stage B); null until asked. */
  let win11 = $state<Win11MenuStatus | null>(null)
  let win11Busy = $state(false)
  let win11Error = $state<string | null>(null)
  onMount(async () => {
    defaultFolder = await ipc.defaultOutputFolder()
    win11 = await ipc.win11MenuStatus().catch(() => null)
  })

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
  const menuTools = $derived(app.tools.filter((tool) => tool.status !== 'planned' && tool.id !== 'editor' && tool.id !== 'text-styler' && tool.id !== 'font-maker').map((tool) => tool.id))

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
        <PackCard id="ffmpeg" />
        <PackCard id="realesrgan" />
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
        <PackCard id="onnxruntime" />
        <PackCard id="birefnet" />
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
      </fieldset>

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

      <fieldset>
        <legend>{t('settings.updates')}</legend>
        <label class="check">
          <input type="checkbox" bind:checked={s.updates.checkOnStart} onchange={saveSettingsSoon} />
          {t('settings.updates.check')}
        </label>
      </fieldset>

      <fieldset>
        <legend>{t('settings.about')}</legend>
        <p class="muted">{t('settings.about.version', { version: __APP_VERSION__ })}</p>
      </fieldset>
      </div>
      </div>
    </div>
  {/if}
</div>

<style>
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

  /* A cabinet of engraved groups; columns so the tall Packs group does not
     leave holes next to it. */
  .cabinet {
    columns: 2 380px;
    column-gap: 24px;
    padding: 28px 32px 40px;
    max-width: 1100px;
  }

  .cabinet fieldset {
    display: flex;
    flex-direction: column;
    gap: 10px;
    margin-bottom: 24px;
    padding: 14px 14px 16px;
    break-inside: avoid;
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
  :global(:root[data-design='simple']) .display {
    animation: none;
  }

  :global(:root[data-design='simple']) .arrow {
    border-inline-end-color: var(--text-1);
    filter: none;
  }
</style>

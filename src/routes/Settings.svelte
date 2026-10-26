<!--
  Settings. Changes apply immediately and are saved after a short pause.
  Sections follow docs/UX.md, "Настройки".
-->
<script lang="ts">
  import { open } from '@tauri-apps/plugin-dialog'
  import { onMount } from 'svelte'

  import { LANGUAGE_NAMES, t } from '../lib/i18n/index.svelte'
  import PackCard from '../lib/components/PackCard.svelte'
  import * as ipc from '../lib/ipc'
  import { app, navigate, saveSettingsSoon } from '../lib/stores/app.svelte'
  import type { ConflictPolicy, ToolId } from '../lib/types'

  const THEMES = [
    'darkblue',
    'black',
    'grey',
    'light',
    'skyblue',
    'dark-green',
    'dark-purple',
    'ember',
    'ocean',
    'wine',
    'paper',
  ]
  const CONFLICTS: ConflictPolicy[] = ['add-number', 'overwrite', 'ask']

  let defaultFolder = $state('')
  onMount(async () => {
    defaultFolder = await ipc.defaultOutputFolder()
  })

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
  const menuTools = $derived(app.tools.filter((tool) => tool.status !== 'planned' && tool.id !== 'editor').map((tool) => tool.id))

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
  <header>
    <button class="btn ghost" onclick={() => navigate({ name: 'home' })}>← {t('nav.home')}</button>
    <h2>{t('settings.title')}</h2>
  </header>

  {#if s}
    <div class="body">
      <section>
        <h3>{t('settings.output')}</h3>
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
      </section>

      <section>
        <h3>{t('settings.privacy')}</h3>
        <label class="check">
          <input type="checkbox" bind:checked={s.privacy.stripMetadata} onchange={saveSettingsSoon} />
          {t('settings.privacy.strip')}
        </label>
        <label class="check">
          <input type="checkbox" bind:checked={s.privacy.allowNetwork} onchange={saveSettingsSoon} />
          {t('settings.privacy.network')}
        </label>
      </section>

      <section>
        <h3>{t('settings.packs')}</h3>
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
        <PackCard id="birefnet-lite" />
        <PackCard id="isnet" />
      </section>

      <section>
        <h3>{t('settings.appearance')}</h3>
        <label class="stack">
          <span class="label">{t('settings.appearance.theme')}</span>
          <select class="field" bind:value={s.appearance.theme} onchange={saveSettingsSoon}>
            {#each THEMES as th (th)}
              <option value={th}>{t(`theme.${th}`)}</option>
            {/each}
          </select>
        </label>
        <label class="check">
          <input type="checkbox" bind:checked={s.appearance.reducedMotion} onchange={saveSettingsSoon} />
          {t('settings.appearance.reducedMotion')}
        </label>
      </section>

      <section>
        <h3>{t('settings.language')}</h3>
        <select class="field" bind:value={s.general.language} onchange={saveSettingsSoon}>
          <option value="system">{t('settings.language.system')}</option>
          {#each Object.entries(LANGUAGE_NAMES) as [code, name] (code)}
            <option value={code}>{name}</option>
          {/each}
        </select>
      </section>

      <section>
        <h3>{t('settings.explorer')}</h3>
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
        {/if}
        <p class="muted small">{t('settings.explorer.note')}</p>
      </section>

      <section>
        <h3>{t('settings.updates')}</h3>
        <label class="check">
          <input type="checkbox" bind:checked={s.updates.checkOnStart} onchange={saveSettingsSoon} />
          {t('settings.updates.check')}
        </label>
      </section>

      <section>
        <h3>{t('settings.about')}</h3>
        <p class="muted">{t('settings.about.version', { version: __APP_VERSION__ })}</p>
      </section>
    </div>
  {/if}
</div>

<style>
  .page {
    display: grid;
    grid-template-rows: auto 1fr;
    height: 100%;
  }

  header {
    display: flex;
    align-items: center;
    gap: 12px;
    height: 48px;
    padding: 0 12px;
    border-bottom: 1px solid var(--border-1);
    background: var(--panel);
  }

  h2 {
    margin: 0;
    font-size: var(--fs-lg);
  }

  .body {
    overflow: auto;
    padding: 8px 32px 40px;
    max-width: 760px;
  }

  section {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 18px 0;
    border-bottom: 1px solid var(--border-1);
  }

  h3 {
    margin: 0 0 4px;
    font-size: var(--fs-md);
    color: var(--text-2);
    text-transform: uppercase;
    letter-spacing: 0.04em;
  }

  .radio {
    display: flex;
    gap: 18px;
  }

  .inline {
    display: flex;
    gap: 8px;
  }

  .grow {
    flex: 1;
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
</style>

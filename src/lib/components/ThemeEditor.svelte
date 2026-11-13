<!--
  The Simple design's theme editor (D-072), after hive's AppearanceSettings
  (github.com/reteren/hive, same author): built-in themes, the user's own
  themes (save the current colours, rename, duplicate, delete) and the five
  colours, each with a picker. Changing a colour repaints the app at once and
  turns the theme into "your colours, not saved".
-->
<script lang="ts">
  import { tick, untrack } from 'svelte'
  import { t } from '../i18n/index.svelte'
  import { hex, parseHex } from '../color'
  import { COLOR_KEYS, type ThemeColors } from '../theme/colors'
  import * as presets from '../theme/presets'
  import type { Settings } from '../types'
  import ColorField from './ColorField.svelte'
  import ThemePreviewCard from './ThemePreviewCard.svelte'

  type Key = keyof ThemeColors
  type NameEditor = { kind: 'create' } | { kind: 'rename' | 'duplicate'; id: string }

  let { appearance, onchange }: { appearance: Settings['appearance']; onchange: () => void } = $props()

  const cur = $derived(presets.normalizeThemeState(appearance))

  let openKey = $state<Key | null>(null)
  let picked = $state<[number, number, number]>([0, 0, 0])
  let nameEditor = $state<NameEditor | null>(null)
  let nameDraft = $state('')
  let nameInput = $state<HTMLInputElement | undefined>()
  let confirmDelete = $state<string | null>(null)
  const deleting = $derived(cur.userThemes.find((p) => p.id === confirmDelete))

  function commit(next: presets.ThemeState): void {
    appearance.theme = next.theme
    appearance.colors = next.colors
    appearance.userThemes = next.userThemes
    onchange()
  }

  function rgbOf(value: string): [number, number, number] {
    const c = parseHex(value) ?? { r: 0, g: 0, b: 0 }
    return [c.r, c.g, c.b]
  }

  function toggle(key: Key): void {
    openKey = openKey === key ? null : key
    if (openKey) picked = rgbOf(cur.colors[openKey])
  }

  // The picker's colour goes into the theme as it moves. Only the picker is
  // watched: a preset chosen while a picker is open must not get the
  // picker's old colour written back into it.
  $effect(() => {
    const [r, g, b] = picked
    untrack(() => {
      const key = openKey
      if (!key) return
      const value = hex({ r, g, b })
      if (value !== cur.colors[key]) commit(presets.setColor(cur, key, value))
    })
  })

  // And the other way: a preset chosen while a picker is open moves the picker.
  $effect(() => {
    const key = openKey
    if (!key) return
    const value = cur.colors[key]
    untrack(() => {
      const [r, g, b] = picked
      if (hex({ r, g, b }) !== value) picked = rgbOf(value)
    })
  })

  function beginName(editor: NameEditor, initial = ''): void {
    confirmDelete = null
    nameEditor = editor
    nameDraft = initial
    void tick().then(() => {
      nameInput?.focus()
      nameInput?.select()
    })
  }

  function saveName(e: SubmitEvent): void {
    e.preventDefault()
    if (!nameEditor) return
    if (nameEditor.kind === 'create') commit(presets.saveAs(cur, nameDraft))
    else if (nameEditor.kind === 'rename') commit(presets.rename(cur, nameEditor.id, nameDraft))
    else commit(presets.duplicate(cur, nameEditor.id, nameDraft))
    nameEditor = null
    nameDraft = ''
  }

  function cancelName(): void {
    nameEditor = null
    nameDraft = ''
  }

  function nameOf(p: presets.ThemePreset): string {
    return presets.isBuiltin(p.id) ? t(`theme.${p.id}`) : p.name
  }
</script>

<div class="editor">
  <span class="label">{t('settings.theme.builtin')}</span>
  <div class="gallery">
    {#each presets.BUILTIN_PRESETS as p (p.id)}
      <ThemePreviewCard
        name={nameOf(p)}
        colors={p.colors}
        active={cur.theme === p.id}
        label={t('settings.theme.apply', { name: nameOf(p) })}
        onclick={() => commit(presets.selectPreset(cur, p.id))}
      />
    {/each}
  </div>

  <div class="row">
    <span class="label grow">{t('settings.theme.yours')}</span>
    <button class="btn" class:primary={cur.theme === ''} onclick={() => beginName({ kind: 'create' })}>
      {t('settings.theme.saveCurrent')}
    </button>
  </div>

  {#if nameEditor}
    <form class="inline-panel" onsubmit={saveName}>
      <input
        class="field grow"
        bind:this={nameInput}
        bind:value={nameDraft}
        maxlength="36"
        autocomplete="off"
        required
        aria-label={t('settings.theme.name')}
        placeholder={t('settings.theme.name')}
        onkeydown={(e) => {
          if (e.key === 'Escape') {
            e.preventDefault()
            e.stopPropagation()
            cancelName()
          }
        }}
      />
      <button class="btn" type="button" onclick={cancelName}>{t('settings.theme.cancel')}</button>
      <button class="btn primary" type="submit">{t('settings.theme.save')}</button>
    </form>
  {:else if deleting}
    <div class="inline-panel" role="alertdialog" aria-label={t('settings.theme.delete')}>
      <span class="grow">{t('settings.theme.deleteAsk', { name: deleting.name })}</span>
      <button class="btn" onclick={() => (confirmDelete = null)}>{t('settings.theme.cancel')}</button>
      <button
        class="btn primary"
        onclick={() => {
          commit(presets.remove(cur, deleting.id))
          confirmDelete = null
        }}>{t('settings.theme.delete')}</button
      >
    </div>
  {/if}

  {#if cur.userThemes.length > 0 || cur.theme === ''}
    <div class="gallery">
      {#if cur.theme === ''}
        <ThemePreviewCard
          name={t('settings.theme.current')}
          badge={t('settings.theme.unsaved')}
          colors={cur.colors}
          active
          label={t('settings.theme.saveCurrent')}
          onclick={() => beginName({ kind: 'create' })}
        />
      {/if}
      {#each cur.userThemes as p (p.id)}
        <div class="tile">
          <ThemePreviewCard
            name={p.name}
            colors={p.colors}
            active={cur.theme === p.id}
            label={t('settings.theme.apply', { name: p.name })}
            onclick={() => commit(presets.selectPreset(cur, p.id))}
          />
          <span class="tools">
            <button class="btn ghost tool" title={t('settings.theme.rename')} onclick={() => beginName({ kind: 'rename', id: p.id }, p.name)}>
              <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M10.5 2.8l2.7 2.7-7.6 7.6H2.9v-2.7z" /></svg>
            </button>
            <button
              class="btn ghost tool"
              title={t('settings.theme.duplicate')}
              onclick={() => beginName({ kind: 'duplicate', id: p.id }, t('settings.theme.copyName', { name: p.name }))}
            >
              <svg viewBox="0 0 16 16" aria-hidden="true"
                ><rect x="5.5" y="5.5" width="8" height="8" rx="1.5" /><path d="M10.5 3.5v-.5a1 1 0 0 0-1-1h-6a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h.5" /></svg
              >
            </button>
            <button
              class="btn ghost tool"
              title={t('settings.theme.delete')}
              onclick={() => {
                nameEditor = null
                confirmDelete = p.id
              }}
            >
              <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M3 4.5h10M6.5 4.5V3h3v1.5M4.5 4.5l.6 8.5h5.8l.6-8.5" /></svg>
            </button>
          </span>
        </div>
      {/each}
    </div>
  {:else}
    <p class="muted small">{t('settings.theme.yoursHint')}</p>
  {/if}

  <span class="label">{t('settings.theme.colors')}</span>
  <div class="colors">
    {#each COLOR_KEYS as key (key)}
      <div class="color-row" class:open={openKey === key}>
        <button class="trigger" aria-expanded={openKey === key} onclick={() => toggle(key)}>
          <span class="chip" style:background={cur.colors[key]} aria-hidden="true"></span>
          <span class="copy">
            <span>{t(`settings.theme.color.${key}`)}</span>
            <span class="muted small">{t(`settings.theme.color.${key}.hint`)}</span>
          </span>
          <span class="hex selectable">{cur.colors[key]}</span>
        </button>
        {#if openKey === key}
          <div class="picker"><ColorField bind:color={picked} squareHeight={110} /></div>
        {/if}
      </div>
    {/each}
  </div>
</div>

<style>
  .editor {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .gallery {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(124px, 1fr));
    gap: 8px;
  }

  .row,
  .inline-panel {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .inline-panel {
    padding: 8px;
    border-radius: var(--r-md);
    background: var(--surface-2);
    box-shadow: inset 0 0 0 1px var(--border-1);
  }

  .grow {
    flex: 1;
    min-width: 0;
  }

  .tile {
    position: relative;
    min-width: 0;
  }

  .tools {
    position: absolute;
    top: 4px;
    right: 4px;
    display: flex;
    gap: 2px;
    padding: 2px;
    border-radius: var(--r-sm);
    background: var(--surface-3);
    opacity: 0;
    transition: opacity var(--dur-fast) var(--ease-out);
  }

  .tile:hover .tools,
  .tools:focus-within {
    opacity: 1;
  }

  .tool {
    width: 22px;
    height: 22px;
    padding: 0;
  }

  .tool svg {
    width: 14px;
    height: 14px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.3;
    stroke-linejoin: round;
  }

  .colors {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .color-row {
    border-radius: var(--r-md);
    background: var(--surface-2);
    box-shadow: inset 0 0 0 1px var(--border-1);
  }

  .trigger {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    padding: 6px 10px;
    border: 0;
    background: none;
    color: inherit;
    font: inherit;
    text-align: start;
    cursor: pointer;
  }

  .chip {
    flex: none;
    width: 22px;
    height: 22px;
    border-radius: var(--r-xs);
    box-shadow: inset 0 0 0 1px var(--border-3);
  }

  .copy {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
  }

  .hex {
    font-family: var(--font-mono);
    font-size: var(--fs-xs);
    color: var(--text-2);
  }

  .picker {
    padding: 0 10px 10px;
  }

  .small {
    margin: 0;
    font-size: var(--fs-xs);
  }
</style>

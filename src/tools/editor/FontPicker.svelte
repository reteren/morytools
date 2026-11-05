<!--
  Font picker of the Editor's text box: every font installed on the machine,
  each name drawn in its own face. Hovering a name previews it on the text
  (onPreview), a click picks it (onPick); leaving the list or closing it
  without a click brings the old font back (onPreview(null)).
-->
<script lang="ts">
  import { tick } from 'svelte'

  import { t } from '../../lib/i18n/index.svelte'

  let {
    value,
    fonts,
    onPick,
    onPreview,
  }: {
    value: string
    fonts: string[]
    onPick: (font: string) => void
    onPreview: (font: string | null) => void
  } = $props()

  let open = $state(false)
  let filter = $state('')
  let root: HTMLDivElement
  let search: HTMLInputElement | undefined = $state()
  let list: HTMLUListElement | undefined = $state()

  const shown = $derived.by(() => {
    const q = filter.trim().toLowerCase()
    return q ? fonts.filter((f) => f.toLowerCase().includes(q)) : fonts
  })

  async function show(): Promise<void> {
    open = true
    filter = ''
    await tick()
    search?.focus()
    list?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'center' })
  }

  function close(): void {
    open = false
    onPreview(null)
  }

  function pick(font: string): void {
    open = false
    onPreview(null)
    onPick(font)
  }
</script>

<svelte:window
  onpointerdown={(e) => {
    if (open && !root.contains(e.target as Node)) close()
  }}
/>

<div class="font-picker" bind:this={root}>
  <button type="button" class="btn trigger" style:font-family={`"${value}"`} aria-haspopup="listbox" aria-expanded={open} onclick={() => (open ? close() : void show())}>
    <span class="value">{value}</span>
  </button>
  {#if open}
    <div class="iron-frame ctx-menu pop">
      <input
        bind:this={search}
        class="field search"
        placeholder={t('editor.fontSearch')}
        bind:value={filter}
        onkeydown={(e) => {
          if (e.key === 'Escape') {
            e.preventDefault()
            e.stopPropagation()
            close()
          } else if (e.key === 'Enter' && shown[0]) {
            e.preventDefault()
            pick(shown[0])
          }
        }}
      />
      <ul class="well list" role="listbox" aria-label={t('editor.opt.font')} bind:this={list} onpointerleave={() => onPreview(null)}>
        {#each shown as font (font)}
          <li role="option" aria-selected={font === value}>
            <button type="button" class="item" style:font-family={`"${font}"`} onpointerenter={() => onPreview(font)} onclick={() => pick(font)}>{font}</button>
          </li>
        {/each}
      </ul>
    </div>
  {/if}
</div>

<style>
  .font-picker {
    position: relative;
  }

  .trigger {
    width: 180px;
    justify-content: flex-start;
    overflow: hidden;
  }

  .value {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .pop {
    position: absolute;
    z-index: 40;
    top: calc(100% + 4px);
    left: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
    width: 260px;
  }

  .search {
    width: 100%;
  }

  .list {
    max-height: 300px;
    padding: 4px;
    overflow-y: auto;
    list-style: none;
  }

  .item {
    display: block;
    width: 100%;
    padding: 5px 8px;
    border: 0;
    background: none;
    color: var(--text-1);
    font-size: var(--fs-lg);
    text-align: start;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    cursor: default;
  }

  .item:hover,
  [aria-selected='true'] > .item {
    background: var(--hover);
    color: var(--text-bright);
  }

  [aria-selected='true'] > .item {
    box-shadow: inset 3px 0 0 var(--hazard);
  }
</style>

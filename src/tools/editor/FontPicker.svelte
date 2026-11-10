<!--
  Font picker of the Editor's text box: every font installed on the machine,
  each name drawn in its own face. Hovering a name previews it on the text
  (onPreview), a click picks it (onPick); leaving the list or closing it
  without a click brings the old font back (onPreview(null)).
-->
<script lang="ts">
  import { tick } from 'svelte'

  import { t } from '../../lib/i18n/index.svelte'
  import { rustField } from '../../lib/rustField'

  let {
    value,
    fonts,
    floating = false,
    onPick,
    onPreview,
  }: {
    value: string
    fonts: string[]
    floating?: boolean
    onPick: (font: string) => void
    onPreview: (font: string | null) => void
  } = $props()

  let open = $state(false)
  let filter = $state('')
  let root: HTMLDivElement
  let search: HTMLInputElement | undefined = $state()
  let list: HTMLUListElement | undefined = $state()
  let pop: HTMLDivElement | undefined = $state()
  let popLeft = $state(0)
  let popTop = $state(0)

  const shown = $derived.by(() => {
    const q = filter.trim().toLowerCase()
    return q ? fonts.filter((f) => f.toLowerCase().includes(q)) : fonts
  })

  async function show(): Promise<void> {
    open = true
    filter = ''
    await tick()
    positionPop()
    search?.focus()
    list?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'center' })
  }

  function positionPop(): void {
    if (!floating || !open || !pop) return
    const button = root.querySelector('button.trigger')
    if (!button) return
    const rect = button.getBoundingClientRect()
    popLeft = Math.max(0, Math.min(rect.left, window.innerWidth - pop.offsetWidth))
    popTop = rect.bottom + 4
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
  onresize={positionPop}
  onpointerdown={(e) => {
    if (open && !root.contains(e.target as Node)) close()
  }}
/>

<div class="font-picker" bind:this={root}>
  <button type="button" class="btn trigger" style:font-family={`"${value}"`} aria-haspopup="listbox" aria-expanded={open} onclick={() => (open ? close() : void show())}>
    <span class="value">{value}</span>
  </button>
  {#if open}
    <!-- A little rust on the frame round the search and the list (2.7.13,
         author: "there is none at all"); the list itself stays clean. -->
    <div
      bind:this={pop}
      class:fixed={floating}
      class="iron-frame ctx-menu pop"
      style:left={floating ? `${popLeft}px` : undefined}
      style:top={floating ? `${popTop}px` : undefined}
      use:rustField={{ seed: 5411, targets: '.search, .list', edges: [1, 0.9, 1, 0.9], edgeReach: 6, reach: 5, halo: 0.85, stains: 0.5, soft: 0.7, blend: true, smooth: 2 }}
    >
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
      <ul class="well list" role="listbox" aria-label={t('editor.opt.font')} data-spark-density="0.5" bind:this={list} onpointerleave={() => onPreview(null)}>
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
    gap: 6px;
    width: 260px;
    padding: 7px;
  }

  .pop.fixed {
    position: fixed;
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

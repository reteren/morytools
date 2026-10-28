<!--
  Text Styler (docs/tools/text-styler.md): typed or pasted text in every
  Unicode style at once.

    text (left) · every style, live, by group (center) · chosen style: distortion, reroll, result, Copy (right)

  The styles are made in Rust (`style_text`) on each change, a little after
  typing stops. Click a card to choose it, double-click to copy it. The text
  and the chosen style are remembered on this computer.
-->
<script lang="ts">
  import { onMount } from 'svelte'

  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { isEditable, shortcutKey } from '../../lib/keys'
  import { toast } from '../../lib/stores/app.svelte'
  import type { TextLatin, TextPreset } from '../../lib/types'

  const STORE_KEY = 'morytools.textStyler'
  const DEBOUNCE_MS = 60

  interface Saved {
    text: string
    selected: string
    intensity: number
    latin: TextLatin
  }

  const saved = load()
  let presets = $state<TextPreset[]>([])
  let results = $state<Record<string, string>>({})
  let text = $state(saved.text)
  let selected = $state(saved.selected)
  let intensity = $state(saved.intensity)
  let latin = $state<TextLatin>(saved.latin)
  let seed = $state(1)
  let error = $state<string | null>(null)
  let timer: ReturnType<typeof setTimeout> | null = null
  let request = 0

  const chosen = $derived(presets.find((p) => p.id === selected) ?? presets[0])
  const result = $derived(chosen ? (results[chosen.id] ?? '') : '')
  const groups = $derived.by(() => {
    const out: { group: string; items: TextPreset[] }[] = []
    for (const p of presets) {
      const g = out.find((x) => x.group === p.group) ?? out[out.push({ group: p.group, items: [] }) - 1]!
      g.items.push(p)
    }
    return out
  })

  function load(): Saved {
    const fallback: Saved = { text: '', selected: 'sigil', intensity: 50, latin: 'auto' }
    try {
      const raw = localStorage.getItem(STORE_KEY)
      return raw ? { ...fallback, ...(JSON.parse(raw) as Partial<Saved>) } : fallback
    } catch {
      return fallback
    }
  }

  function remember(): void {
    try {
      localStorage.setItem(STORE_KEY, JSON.stringify({ text, selected, intensity, latin } satisfies Saved))
    } catch {
      // Not remembered this time; nothing else depends on it.
    }
  }

  async function restyle(): Promise<void> {
    const id = ++request
    const source = text.trim() ? text : t('text.sample')
    try {
      const styled = await ipc.styleText(source, { intensity, seed, latin })
      if (id !== request) return
      results = Object.fromEntries(styled.map((s) => [s.id, s.text]))
      error = null
    } catch (e) {
      if (id === request) error = errorText(ipc.asMoryError(e))
    }
  }

  function changed(): void {
    remember()
    if (timer) clearTimeout(timer)
    timer = setTimeout(() => void restyle(), DEBOUNCE_MS)
  }

  function reroll(): void {
    const values = new Uint32Array(1)
    crypto.getRandomValues(values)
    seed = values[0]!
    void restyle()
  }

  function choose(id: string): void {
    selected = id
    remember()
  }

  async function copy(value: string): Promise<void> {
    try {
      await ipc.copyTextToClipboard(value)
      toast(t('text.copied'))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  function onKey(e: KeyboardEvent): void {
    const k = shortcutKey(e)
    if ((e.ctrlKey || e.metaKey) && e.shiftKey && k === 'c') {
      e.preventDefault()
      void copy(result)
      return
    }
    if (isEditable(e.target) || e.ctrlKey || e.metaKey || e.altKey) return
    if (k === 'r' && chosen?.random) {
      e.preventDefault()
      reroll()
    }
  }

  onMount(() => {
    void ipc.textStyles().then((list) => {
      presets = list
      if (!list.some((p) => p.id === selected)) selected = list[0]?.id ?? ''
    })
    void restyle()
    return () => {
      if (timer) clearTimeout(timer)
    }
  })
</script>

<svelte:window onkeydown={onKey} />

<div class="tool">
  <!-- the text -->
  <aside class="input">
    <label class="label" for="text-styler-input">{t('text.input')}</label>
    <textarea
      id="text-styler-input"
      placeholder={t('text.placeholder')}
      bind:value={text}
      oninput={changed}
      spellcheck="false"
    ></textarea>
    <span class="small muted">{t('text.chars', { count: [...text].length })}</span>
  </aside>

  <!-- every style -->
  <main class="styles">
    {#each groups as g (g.group)}
      <section>
        <h3 class="small muted">{t(`text.group.${g.group}`)}</h3>
        <div class="cards">
          {#each g.items as p (p.id)}
            <button
              class="card"
              class:active={p.id === chosen?.id}
              title={t('text.cardTip')}
              onclick={() => choose(p.id)}
              ondblclick={() => copy(results[p.id] ?? '')}
            >
              <span class="name small">{t(`text.preset.${p.id}`)}</span>
              <span class="glyphs">{results[p.id] ?? ''}</span>
            </button>
          {/each}
        </div>
      </section>
    {/each}
  </main>

  <!-- the chosen style -->
  <aside class="panel">
    {#if chosen}
      <div>
        <h2>{t(`text.preset.${chosen.id}`)}</h2>
        <p class="small muted">{t(`text.about.${chosen.id}`)}</p>
      </div>

      {#if chosen.tunable}
        <label class="opt">
          <span class="row-head small">{t('text.intensity')} <span class="mono">{intensity}</span></span>
          <input
            type="range"
            min="0"
            max="100"
            step="1"
            value={intensity}
            oninput={(e) => {
              intensity = e.currentTarget.valueAsNumber
              changed()
            }}
          />
        </label>
      {/if}

      {#if chosen.random}
        <button class="btn" onclick={reroll} title={t('text.rerollTip')}>{t('text.reroll')} <kbd>R</kbd></button>
      {/if}

      <div class="opt">
        <span class="small">{t('text.latin')}</span>
        <div class="segmented" role="group" aria-label={t('text.latin')}>
          {#each ['auto', 'always', 'never'] as const as option (option)}
            <button
              class:on={latin === option}
              onclick={() => {
                latin = option
                changed()
              }}>{t(`text.latin.${option}`)}</button
            >
          {/each}
        </div>
      </div>

      <div class="opt grow">
        <span class="small">{t('text.result')}</span>
        <textarea class="glyphs result" readonly value={result}></textarea>
      </div>

      {#if error}<p class="small error">{error}</p>{/if}

      <button class="btn primary" disabled={!result} onclick={() => copy(result)} title={t('text.copyTip')}>
        {t('text.copy')}
      </button>
    {/if}
  </aside>
</div>

<style>
  .tool {
    display: grid;
    grid-template-columns: 280px 1fr 320px;
    height: 100%;
    min-height: 0;
  }

  .input {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-height: 0;
    padding: 16px;
    border-inline-end: 1px solid var(--border-1);
  }

  .input textarea {
    flex: 1;
    min-height: 0;
    resize: none;
  }

  textarea {
    padding: 10px;
    border: 1px solid var(--border-2);
    border-radius: var(--r-md);
    background: var(--input-bg);
    color: inherit;
    font: inherit;
    font-size: var(--fs-lg);
  }

  .styles {
    overflow: auto;
    padding: 12px 16px 24px;
  }

  section + section {
    margin-top: 14px;
  }

  h3 {
    margin: 0 0 8px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
  }

  .cards {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(260px, 1fr));
    gap: var(--grid-gap);
  }

  .card {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
    padding: 10px 12px;
    border: 1px solid var(--border-1);
    border-radius: var(--card-radius);
    background: var(--panel);
    color: inherit;
    text-align: start;
    cursor: pointer;
  }

  .card:hover {
    background: var(--hover);
  }

  .card.active {
    border-color: var(--accent);
    background: var(--accent-soft);
  }

  .name {
    color: var(--text-2);
  }

  .glyphs {
    font-family: var(--font-glyphs);
    font-size: var(--fs-lg);
    line-height: 1.7;
    overflow-wrap: anywhere;
  }

  /* Three lines at most; Zalgo marks stay inside the card. */
  .card .glyphs {
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
    white-space: pre-wrap;
  }

  .panel {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-height: 0;
    overflow: auto;
    padding: 16px;
    border-inline-start: 1px solid var(--border-1);
    background: var(--panel);
  }

  h2 {
    margin: 0 0 4px;
    font-size: var(--fs-xl);
  }

  .opt {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .opt.grow {
    flex: 1;
    min-height: 120px;
  }

  .result {
    flex: 1;
    resize: none;
  }

  .row-head {
    display: flex;
    justify-content: space-between;
  }

  .mono {
    font-family: var(--font-mono);
  }

  .segmented {
    display: flex;
    gap: 4px;
  }

  .segmented button {
    flex: 1;
    padding: 6px 8px;
    border: 1px solid var(--border-2);
    border-radius: var(--r-sm);
    background: none;
    color: inherit;
    font: inherit;
    font-size: var(--fs-sm);
    cursor: pointer;
  }

  .segmented button.on {
    border-color: var(--accent);
    background: var(--accent-soft);
  }

  .small {
    font-size: var(--fs-sm);
  }

  .error {
    color: var(--danger);
  }
</style>

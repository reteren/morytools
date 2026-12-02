<!--
  Text Styler (docs/tools/text-styler.md): typed or pasted text in every
  Unicode style at once.

    text (left) · every style, live, by group (center) · chosen style: distortion, reroll, result, Copy,
    and the result as a picture (right)

  The styles are made in Rust (`style_text`) on each change, a little after
  typing stops. Click a card to choose it, double-click to copy it. The text
  and the chosen style are remembered on this computer. The picture (PNG,
  transparent or on a colour) is drawn in Rust too, with the system fonts, and
  shown here as it will be saved.

  Mix: several styles in one text (blended inside every word, a style per
  word, or one over another). Ctrl+click or the + on a card adds a style.

  My presets: a style or a mix saved under a name, with its intensity, seed
  and alphabet, shown as cards above the styles (D-111).

  Symbols (under the styles): decorative Unicode symbols by theme and whole
  blocks; a click puts one into the text where the caret is, a right click
  copies it.

  The ASCII tab (AsciiTab.svelte) turns pictures into characters: it takes
  the text as styled here, and every style and preset as a character set.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import ColorButton from '../../lib/components/ColorButton.svelte'
  import { save } from '@tauri-apps/plugin-dialog'

  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { confirm } from '../../lib/stores/confirm.svelte'
  import { isEditable, shortcutKey, modKey } from '../../lib/keys'
  import { evalNumber, numeric } from '../../lib/numeric'
  import { screenGuard, toast, toastSaved } from '../../lib/stores/app.svelte'
  import type { StagedResult, TextImageParams, TextLatin, TextMixMode, TextPreset } from '../../lib/types'
  import AsciiTab, { type CharSource } from './AsciiTab.svelte'
  import { SYMBOL_SETS } from './symbols'

  const STORE_KEY = 'morytools.textStyler'
  const DEBOUNCE_MS = 60
  /** `selected` when the mix is chosen rather than one style. */
  const MIX = 'mix'
  /** `selected` for one of my presets: this and its id. */
  const PRESET = 'preset:'
  /** What a style does to letters, for the ASCII tab's character sets. */
  const ALPHABET = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789'

  /** A style or a mix saved under a name (D-111). */
  interface UserPreset {
    id: string
    name: string
    styles: string[]
    mode: TextMixMode
    intensity: number
    seed: number
    latin: TextLatin
  }
  const PICTURE_DEBOUNCE_MS = 250

  interface Saved {
    text: string
    selected: string
    intensity: number
    latin: TextLatin
    fontSize: number
    textColor: string
    background: 'none' | 'color'
    backgroundColor: string
    pictureWidth: number | null
    pictureHeight: number | null
    mix: string[]
    mixBy: TextMixMode
    symbolSet: string
    recentSymbols: string[]
    tab: 'styles' | 'ascii'
    presets: UserPreset[]
  }

  /** How many symbols "Recent" keeps. */
  const RECENT_MAX = 48

  const saved = load()
  let tab = $state<'styles' | 'ascii'>(saved.tab)
  let presets = $state<TextPreset[]>([])
  let results = $state<Record<string, string>>({})
  let text = $state(saved.text)
  let selected = $state(saved.selected)
  let intensity = $state(saved.intensity)
  let latin = $state<TextLatin>(saved.latin)
  let fontSize = $state(saved.fontSize)
  let textColor = $state(saved.textColor)
  let background = $state<'none' | 'color'>(saved.background)
  let backgroundColor = $state(saved.backgroundColor)
  let pictureWidth = $state<number | null>(saved.pictureWidth)
  let pictureHeight = $state<number | null>(saved.pictureHeight)
  let mix = $state<string[]>(saved.mix)
  let mixMode = $state<TextMixMode>(saved.mixBy)
  let mixResult = $state('')
  let symbolSet = $state(saved.symbolSet)
  let recentSymbols = $state<string[]>(saved.recentSymbols)
  let userPresets = $state<UserPreset[]>(saved.presets)
  /** Each preset over the text. */
  let presetResults = $state<Record<string, string>>({})
  /** The preset the mix was loaded from: Save can update it. */
  let editing = $state<string | null>(null)
  let presetName = $state('')
  /** Every style and preset as characters for the ASCII tab. */
  let charSources = $state<CharSource[]>([])
  let sourcesRequest = 0
  let input: HTMLTextAreaElement
  const symbolSets = $derived(recentSymbols.length ? [{ id: 'recent', symbols: recentSymbols }, ...SYMBOL_SETS] : SYMBOL_SETS)
  const shownSymbols = $derived((symbolSets.find((x) => x.id === symbolSet) ?? symbolSets[0]!).symbols)
  let mixRequest = 0
  let picture = $state<StagedResult | null>(null)
  let pictureFor = ''
  let pictureTimer: ReturnType<typeof setTimeout> | null = null
  let pictureRequest = 0
  let seed = $state(1)
  let error = $state<string | null>(null)
  let timer: ReturnType<typeof setTimeout> | null = null
  let request = 0

  const isMix = $derived(selected === MIX)
  const chosenPreset = $derived(selected.startsWith(PRESET) ? userPresets.find((u) => PRESET + u.id === selected) : undefined)
  const chosen = $derived(isMix || chosenPreset ? undefined : (presets.find((p) => p.id === selected) ?? presets[0]))
  const result = $derived(
    isMix ? mixResult : chosenPreset ? (presetResults[chosenPreset.id] ?? '') : chosen ? (results[chosen.id] ?? '') : '',
  )
  const editingPreset = $derived(userPresets.find((u) => u.id === editing))
  const groups = $derived.by(() => {
    const out: { group: string; items: TextPreset[] }[] = []
    for (const p of presets) {
      const g = out.find((x) => x.group === p.group) ?? out[out.push({ group: p.group, items: [] }) - 1]!
      g.items.push(p)
    }
    return out
  })

  function load(): Saved {
    const fallback: Saved = {
      text: '',
      selected: 'sigil',
      intensity: 50,
      latin: 'auto',
      fontSize: 64,
      textColor: '#ffffff',
      background: 'none',
      backgroundColor: '#1e1e24',
      pictureWidth: null,
      pictureHeight: null,
      mix: [],
      mixBy: 'blend',
      symbolSet: 'favorites',
      recentSymbols: [],
      tab: 'styles',
      presets: [],
    }
    try {
      const raw = localStorage.getItem(STORE_KEY)
      const out = raw ? { ...fallback, ...(JSON.parse(raw) as Partial<Saved>) } : fallback
      out.presets = Array.isArray(out.presets) ? out.presets.filter(validPreset) : []
      return out
    } catch {
      return fallback
    }
  }

  function validPreset(u: unknown): u is UserPreset {
    const x = u as UserPreset
    return (
      !!x &&
      typeof x.id === 'string' &&
      typeof x.name === 'string' &&
      Array.isArray(x.styles) &&
      x.styles.length > 0 &&
      x.styles.every((s) => typeof s === 'string') &&
      ['blend', 'words', 'layers'].includes(x.mode) &&
      Number.isFinite(x.intensity) &&
      Number.isFinite(x.seed) &&
      ['auto', 'always', 'never'].includes(x.latin)
    )
  }

  function remember(): void {
    try {
      const values: Saved = {
        text,
        selected,
        intensity,
        latin,
        fontSize,
        textColor,
        background,
        backgroundColor,
        pictureWidth,
        pictureHeight,
        mix,
        mixBy: mixMode,
        symbolSet,
        recentSymbols,
        tab,
        presets: $state.snapshot(userPresets),
      }
      localStorage.setItem(STORE_KEY, JSON.stringify(values))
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
    await remix()
    await restylePresets(id)
  }

  /** One preset over a text, with its own settings. */
  function presetText(u: UserPreset, source: string): Promise<string> {
    return ipc.styleMix(source, u.styles, u.mode, { intensity: u.intensity, seed: u.seed, latin: u.latin })
  }

  async function restylePresets(id = request): Promise<void> {
    const source = text.trim() ? text : t('text.sample')
    const out: Record<string, string> = {}
    for (const u of userPresets) {
      try {
        out[u.id] = await presetText(u, source)
      } catch {
        // A style this version no longer has: the card stays empty.
      }
    }
    if (id === request) presetResults = out
  }

  /** The letters each style and preset turns the alphabet into. */
  async function updateCharSources(): Promise<void> {
    const id = ++sourcesRequest
    const unique = (s: string): string => {
      const out: string[] = []
      for (const c of s.normalize('NFC').replace(/[\p{M}\p{Z}\p{C}]/gu, '')) if (!out.includes(c)) out.push(c)
      return out.slice(0, 500).join('')
    }
    const plain = unique(ALPHABET)
    const seen = new Set<string>([plain])
    const list: CharSource[] = []
    try {
      const styled = await ipc.styleText(ALPHABET, { intensity: 50, seed: 1, latin: 'auto' })
      for (const s of styled) {
        const chars = unique(s.text)
        if (chars.length < 2 || seen.has(chars)) continue
        seen.add(chars)
        list.push({ id: `style:${s.id}`, label: t('ascii.from.style', { name: t(`text.preset.${s.id}`) }), chars })
      }
      for (const u of userPresets) {
        const chars = unique(await presetText(u, ALPHABET))
        if (chars.length >= 2) list.push({ id: `preset:${u.id}`, label: t('ascii.from.preset', { name: u.name }), chars })
      }
    } catch {
      // The sets that came are enough.
    }
    if (id === sourcesRequest) charSources = list
  }

  // ---- my presets ---------------------------------------------------------------------

  /** What is chosen now (a style or the mix), under a name. */
  function savePreset(): void {
    const styles = isMix ? $state.snapshot(mix) : chosen ? [chosen.id] : []
    if (styles.length === 0) return
    const name = presetName.trim() || styles.map((id) => t(`text.preset.${id}`)).join(' + ')
    const u: UserPreset = { id: crypto.randomUUID(), name, styles, mode: mixMode, intensity, seed, latin }
    userPresets = [...userPresets, u]
    presetName = ''
    selected = PRESET + u.id
    editing = null
    remember()
    void restylePresets()
    void updateCharSources()
    toast(t('text.mine.saved', { name }))
  }

  /** The preset the mix came from, with the mix as it is now. */
  function updatePreset(): void {
    const target = editingPreset
    if (!target || mix.length === 0) return
    const next: UserPreset = { ...target, styles: $state.snapshot(mix), mode: mixMode, intensity, seed, latin }
    userPresets = userPresets.map((u) => (u.id === target.id ? next : u))
    selected = PRESET + target.id
    editing = null
    remember()
    void restylePresets()
    void updateCharSources()
    toast(t('text.mine.saved', { name: target.name }))
  }

  /** Into the mix, to change it: Update puts it back. */
  function editPreset(u: UserPreset): void {
    mix = [...u.styles]
    mixMode = u.mode
    intensity = u.intensity
    seed = u.seed
    latin = u.latin
    editing = u.id
    selected = MIX
    remember()
    void restyle()
  }

  function renamePreset(u: UserPreset, name: string): void {
    const clean = name.trim()
    if (!clean || clean === u.name) return
    userPresets = userPresets.map((x) => (x.id === u.id ? { ...x, name: clean } : x))
    remember()
    void updateCharSources()
  }

  async function deletePreset(u: UserPreset): Promise<void> {
    if (!(await confirm(t('text.mine.deleteAsk', { name: u.name }), { kind: 'warning', okLabel: t('text.mine.delete') }))) return
    userPresets = userPresets.filter((x) => x.id !== u.id)
    if (selected === PRESET + u.id) selected = presets[0]?.id ?? ''
    if (editing === u.id) editing = null
    remember()
    void updateCharSources()
  }

  async function remix(): Promise<void> {
    const id = ++mixRequest
    if (mix.length === 0) {
      mixResult = ''
      return
    }
    const source = text.trim() ? text : t('text.sample')
    try {
      const styled = await ipc.styleMix(source, $state.snapshot(mix), mixMode, { intensity, seed, latin })
      if (id === mixRequest) mixResult = styled
    } catch (e) {
      if (id === mixRequest) error = errorText(ipc.asMoryError(e))
    }
  }

  /** In or out of the mix; the mix becomes the chosen one. */
  function toggleMix(id: string): void {
    mix = mix.includes(id) ? mix.filter((m) => m !== id) : [...mix, id]
    selected = MIX
    remember()
    void remix()
  }

  function setMixMode(mode: TextMixMode): void {
    mixMode = mode
    remember()
    void remix()
  }

  function changed(): void {
    remember()
    if (timer) clearTimeout(timer)
    timer = setTimeout(() => void restyle(), DEBOUNCE_MS)
  }

  function randomSeed(): number {
    const values = new Uint32Array(1)
    crypto.getRandomValues(values)
    return values[0]!
  }

  function reroll(): void {
    seed = randomSeed()
    void restyle()
  }

  function choose(e: MouseEvent, id: string): void {
    if (e.ctrlKey || e.metaKey) {
      toggleMix(id)
      return
    }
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

  // ---- symbols ------------------------------------------------------------------------

  /** Into the text where the caret is (or over the selection); Ctrl+Z takes it back. */
  function insertSymbol(sym: string): void {
    input.focus()
    // execCommand keeps the field's own undo; a field that refuses gets the plain way.
    if (!document.execCommand('insertText', false, sym)) {
      const { selectionStart: a, selectionEnd: b } = input
      text = text.slice(0, a) + sym + text.slice(b)
      changed()
      queueMicrotask(() => input.setSelectionRange(a + sym.length, a + sym.length))
    }
    recentSymbols = [sym, ...recentSymbols.filter((x) => x !== sym)].slice(0, RECENT_MAX)
    remember()
  }

  function pickSet(id: string): void {
    symbolSet = id
    remember()
  }

  function codeOf(sym: string): string {
    return [...sym]
      .filter((c) => c !== '\uFE0E')
      .map((c) => `U+${c.codePointAt(0)!.toString(16).toUpperCase().padStart(4, '0')}`)
      .join(' ')
  }

  // ---- picture --------------------------------------------------------------------

  function rgb(hex: string): [number, number, number] {
    const n = Number.parseInt(hex.slice(1), 16)
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255]
  }

  function imageParams(): TextImageParams {
    return {
      fontSize,
      color: rgb(textColor),
      background: background === 'color' ? rgb(backgroundColor) : null,
      padding: 0.5,
      width: pictureWidth,
      height: pictureHeight,
    }
  }

  /** A size field: empty is "auto", otherwise 1–16384 px. */
  function sizeValue(raw: string, previous: number | null): number | null {
    if (raw.trim() === '') return null
    const v = Math.round(evalNumber(raw))
    return Number.isFinite(v) && v >= 1 && v <= 16384 ? v : previous
  }

  /** What the picture shows; it is redrawn when this changes. */
  const pictureKey = $derived(
    JSON.stringify([result, fontSize, textColor, background, backgroundColor, pictureWidth, pictureHeight]),
  )

  $effect(() => {
    const key = pictureKey
    if (key === pictureFor) return
    if (pictureTimer) clearTimeout(pictureTimer)
    pictureTimer = setTimeout(() => void drawPicture(), PICTURE_DEBOUNCE_MS)
  })

  async function drawPicture(): Promise<StagedResult | null> {
    if (!result.trim()) {
      picture = null
      return null
    }
    const id = ++pictureRequest
    const key = pictureKey
    try {
      const staged = await ipc.textRender(result, imageParams())
      if (id === pictureRequest) {
        picture = staged
        pictureFor = key
      }
      return staged
    } catch (e) {
      if (id === pictureRequest) toast(errorText(ipc.asMoryError(e)))
      return null
    }
  }

  /** The picture of what is on screen now, drawn if it is not yet. */
  async function currentPicture(): Promise<StagedResult | null> {
    if (picture && pictureFor === pictureKey) return picture
    if (pictureTimer) clearTimeout(pictureTimer)
    return drawPicture()
  }

  async function savePicture(): Promise<void> {
    const staged = await currentPicture()
    if (!staged) return
    try {
      const dest = await save({
        defaultPath: `${isMix ? 'mix' : chosenPreset ? chosenPreset.name.replace(/[\\/:*?"<>|]/g, '_') : (chosen?.id ?? 'text')}.png`,
        filters: [{ name: 'PNG', extensions: ['png'] }],
      })
      if (!dest) return
      const path = await ipc.saveResultTo(staged.path, dest)
      toastSaved(path)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function copyPicture(): Promise<void> {
    const staged = await currentPicture()
    if (!staged) return
    try {
      await ipc.copyImageToClipboard(staged.path)
      toast(t('result.copied'))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  /** Hidden tools stay mounted (D-053): keys belong to the one on screen. */
  const onScreen = screenGuard()

  function setTab(next: 'styles' | 'ascii'): void {
    tab = next
    remember()
  }

  function onKey(e: KeyboardEvent): void {
    if (tab !== 'styles' || !onScreen()) return
    const k = shortcutKey(e)
    if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && k === 's') {
      e.preventDefault()
      void savePicture()
      return
    }
    if ((e.ctrlKey || e.metaKey) && e.shiftKey && k === 'c') {
      e.preventDefault()
      void copy(result)
      return
    }
    if (isEditable(e.target) || e.ctrlKey || e.metaKey || e.altKey) return
    if (k === 'r' && (isMix || (!chosenPreset && chosen?.random))) {
      e.preventDefault()
      reroll()
    }
  }

  onMount(() => {
    void ipc.textStyles().then((list) => {
      presets = list
      mix = mix.filter((id) => list.some((p) => p.id === id))
      const known = selected === MIX || list.some((p) => p.id === selected) || userPresets.some((u) => PRESET + u.id === selected)
      if (!known) selected = list[0]?.id ?? ''
    })
    void restyle()
    void updateCharSources()
    return () => {
      if (timer) clearTimeout(timer)
      if (pictureTimer) clearTimeout(pictureTimer)
    }
  })
</script>

<svelte:window onkeydown={onKey} />

{#snippet tabs()}
  <div class="tabs" role="tablist">
    {#each ['styles', 'ascii'] as const as id (id)}
      <button class="btn" class:primary={tab === id} role="tab" aria-selected={tab === id} onclick={() => setTab(id)}>{t(`text.tab.${id}`)}</button>
    {/each}
  </div>
{/snippet}

<!-- Both tabs stay mounted, so each keeps what is in it. -->
<AsciiTab active={tab === 'ascii'} {tabs} onOpen={() => setTab('ascii')} styledText={result} {charSources} />

<div class="tool" hidden={tab !== 'styles'}>
  <!-- the text -->
  <aside class="input well beam-r">
    <label class="label" for="text-styler-input">{t('text.input')}</label>
    <textarea
      bind:this={input}
      class="field"
      id="text-styler-input"
      placeholder={t('text.placeholder')}
      bind:value={text}
      oninput={changed}
      spellcheck="false"
    ></textarea>
    <span class="small muted">{t('text.chars', { count: [...text].length })}</span>
  </aside>

  <div class="center">
    <!-- every style -->
    <main class="styles well">
      <section>
        <div class="group-head">
          <h3 class="small muted">{t('text.group.mix')}</h3>
        </div>
        <button class="card mix-card" class:active={isMix} onclick={() => (selected = MIX, remember())} ondblclick={() => copy(mixResult)}>
          <span class="name small">
            {#if mix.length > 0}
              {mix.map((id) => t(`text.preset.${id}`)).join(' + ')} · {t(`text.mix.mode.${mixMode}`)}
            {:else}
              {t('text.mix.empty')}
            {/if}
          </span>
          {#if mixResult}<span class="glyphs">{mixResult}</span>{/if}
        </button>
      </section>
      <section>
        <h3 class="small muted">{t('text.group.mine')}</h3>
        {#if userPresets.length > 0}
          <div class="cards">
            {#each userPresets as u (u.id)}
              <div class="cell">
                <button
                  class="card"
                  class:active={selected === PRESET + u.id}
                  title={t('text.mine.cardTip')}
                  onclick={() => {
                    selected = PRESET + u.id
                    remember()
                  }}
                  ondblclick={() => copy(presetResults[u.id] ?? '')}
                >
                  <span class="name small">{u.name}</span>
                  <span class="glyphs">{presetResults[u.id] ?? ''}</span>
                </button>
              </div>
            {/each}
          </div>
        {:else}
          <p class="small muted">{t('text.mine.none')}</p>
        {/if}
      </section>
      {#each groups as g (g.group)}
        <section>
          <h3 class="small muted">{t(`text.group.${g.group}`)}</h3>
          <div class="cards">
            {#each g.items as p (p.id)}
              {@const inMix = mix.indexOf(p.id)}
              <div class="cell">
                <button
                  class="card"
                  class:active={p.id === chosen?.id}
                  class:mixed={inMix >= 0}
                  title={t('text.cardTip')}
                  onclick={(e) => choose(e, p.id)}
                  ondblclick={(e) => modKey(e) || copy(results[p.id] ?? '')}
                >
                  <span class="name small">{t(`text.preset.${p.id}`)}</span>
                  <span class="glyphs">{results[p.id] ?? ''}</span>
                </button>
                <button
                  class="to-mix btn"
                  class:on={inMix >= 0}
                  class:primary={inMix >= 0}
                  title={inMix >= 0 ? t('text.mix.remove') : t('text.mix.add')}
                  aria-label={inMix >= 0 ? t('text.mix.remove') : t('text.mix.add')}
                  onclick={() => toggleMix(p.id)}>{inMix >= 0 ? inMix + 1 : '+'}</button
                >
              </div>
            {/each}
          </div>
        </section>
      {/each}
    </main>

    <!-- symbols to put into the text -->
    <section class="symbols well beam-t" aria-label={t('text.symbols')}>
      <nav class="sets" aria-label={t('text.symbols')}>
        <h3 class="small muted">{t('text.symbols')}</h3>
        {#each symbolSets as set, i (set.id)}
          {#if set.id.startsWith('block.') && !symbolSets[i - 1]?.id.startsWith('block.')}
            <h3 class="small muted blocks-head">{t('text.symbols.blocks')}</h3>
          {/if}
          <button class="set small" class:active={set.id === (symbolSets.find((x) => x.id === symbolSet) ?? symbolSets[0]!).id} onclick={() => pickSet(set.id)}>
            <span>{t(`text.symbols.set.${set.id}`)}</span>
            <span class="count">{set.symbols.length}</span>
          </button>
        {/each}
      </nav>
      <div class="board">
        <div class="keys">
          {#each shownSymbols as sym (sym)}
            <button
              class="key glyphs"
              title={`${codeOf(sym)} · ${t('text.symbols.keyTip')}`}
              onclick={() => insertSymbol(sym)}
              oncontextmenu={(e) => {
                e.preventDefault()
                void copy(sym)
              }}>{sym}</button
            >
          {/each}
        </div>
        <span class="hint small muted">{t('text.symbols.hint')}</span>
      </div>
    </section>
  </div>

  <!-- the chosen style -->
  <aside class="panel plate rusted beam-l">
    {@render tabs()}
    {#if isMix}
      <div>
        <h2 class="stamp">{t('text.mix')}</h2>
        <p class="small muted">{t('text.mix.about')}</p>
      </div>

      {#if mix.length > 0}
        <div class="chips">
          {#each mix as id, i (id)}
            <span class="chip well small">
              <span class="muted">{i + 1}</span>
              {t(`text.preset.${id}`)}
              <button class="btn ghost x" title={t('text.mix.remove')} aria-label={t('text.mix.remove')} onclick={() => toggleMix(id)}>×</button>
            </span>
          {/each}
        </div>
      {:else}
        <p class="small muted">{t('text.mix.empty')}</p>
      {/if}

      <div class="opt">
        <span class="small">{t('text.mix.mode')}</span>
        <div class="segmented" role="group" aria-label={t('text.mix.mode')}>
          {#each ['blend', 'words', 'layers'] as const as option (option)}
            <button class="btn" aria-pressed={mixMode === option} title={t(`text.mix.mode.${option}Tip`)} onclick={() => setMixMode(option)}
              >{t(`text.mix.mode.${option}`)}</button
            >
          {/each}
        </div>
      </div>

      <div class="buttons">
        <button class="btn" disabled={mix.length === 0} onclick={() => { mix = []; editing = null; remember(); void remix() }}>{t('text.mix.clear')}</button>
      </div>
    {:else if chosenPreset}
      <div>
        <h2 class="stamp">{chosenPreset.name}</h2>
        <p class="small muted">
          {chosenPreset.styles.map((id) => t(`text.preset.${id}`)).join(' + ')}{#if chosenPreset.styles.length > 1}
            · {t(`text.mix.mode.${chosenPreset.mode}`)}{/if}
        </p>
      </div>
      <label class="opt">
        <span class="small">{t('text.mine.name')}</span>
        <input class="field" type="text" value={chosenPreset.name} onchange={(e) => renamePreset(chosenPreset, e.currentTarget.value)} />
      </label>
      <div class="buttons">
        <button class="btn" onclick={() => editPreset(chosenPreset)} title={t('text.mine.editTip')}>{t('text.mine.edit')}</button>
        <button class="btn" onclick={() => void deletePreset(chosenPreset)}>{t('text.mine.delete')}</button>
      </div>
    {:else if chosen}
      <div>
        <h2 class="stamp">{t(`text.preset.${chosen.id}`)}</h2>
        <p class="small muted">{t(`text.about.${chosen.id}`)}</p>
      </div>
    {/if}

    {#if (chosen && !chosenPreset) || (isMix && mix.length > 0)}
      <div class="opt">
        <span class="small">{t('text.mine.saveAs')}</span>
        <div class="name-row">
          <input
            class="field"
            type="text"
            placeholder={t('text.mine.name')}
            aria-label={t('text.mine.name')}
            bind:value={presetName}
            onkeydown={(e) => {
              if (e.key === 'Enter') savePreset()
            }}
          />
          <button class="btn" onclick={savePreset} title={t('text.mine.saveTip')}>{t('text.mine.save')}</button>
        </div>
        {#if isMix && editingPreset}
          <button class="btn" onclick={updatePreset}>{t('text.mine.update', { name: editingPreset.name })}</button>
        {/if}
      </div>
    {/if}

    {#if chosen || isMix || chosenPreset}
      {#if !chosenPreset && (isMix || chosen?.tunable)}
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

      {#if !chosenPreset && (isMix || chosen?.random)}
        <button class="btn" onclick={reroll} title={`${t('text.rerollTip')} (R)`}>{t('text.reroll')}</button>
      {/if}

      <div class="opt">
        <span class="small">{t('text.latin')}</span>
        <div class="segmented" role="group" aria-label={t('text.latin')}>
          {#each ['auto', 'always', 'never'] as const as option (option)}
            <button
              class="btn"
              aria-pressed={latin === option}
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
        <textarea class="glyphs result field" readonly value={result}></textarea>
      </div>

      {#if error}<p class="small error-text">{error}</p>{/if}

      <button class="btn primary" disabled={!result} onclick={() => copy(result)} title={t('text.copyTip')}>
        {t('text.copy')}
      </button>

      <section class="picture">
        <span class="label stamp">{t('text.picture')}</span>
        <label class="opt">
          <span class="row-head small">{t('text.fontSize')} <span class="mono">{fontSize}</span></span>
          <input
            type="range"
            min="12"
            max="200"
            step="2"
            value={fontSize}
            oninput={(e) => {
              fontSize = e.currentTarget.valueAsNumber
              remember()
            }}
          />
        </label>
        <div class="size" title={t('text.sizeTip')}>
          <label class="small">
            {t('text.width')}
            <input
              class="field"
              type="text"
              inputmode="numeric"
              use:numeric
              min="1"
              max="16384"
              placeholder={pictureWidth === null && picture?.width ? String(picture.width) : t('text.sizeAuto')}
              value={pictureWidth ?? ''}
              onchange={(e) => {
                pictureWidth = sizeValue(e.currentTarget.value, pictureWidth)
                e.currentTarget.value = pictureWidth === null ? '' : String(pictureWidth)
                remember()
              }}
            />
          </label>
          <span class="times muted">×</span>
          <label class="small">
            {t('text.height')}
            <input
              class="field"
              type="text"
              inputmode="numeric"
              use:numeric
              min="1"
              max="16384"
              placeholder={pictureHeight === null && picture?.height ? String(picture.height) : t('text.sizeAuto')}
              value={pictureHeight ?? ''}
              onchange={(e) => {
                pictureHeight = sizeValue(e.currentTarget.value, pictureHeight)
                e.currentTarget.value = pictureHeight === null ? '' : String(pictureHeight)
                remember()
              }}
            />
          </label>
          <button
            class="btn ghost"
            disabled={pictureWidth === null && pictureHeight === null}
            onclick={() => {
              pictureWidth = null
              pictureHeight = null
              remember()
            }}>{t('text.sizeAuto')}</button
          >
        </div>
        <div class="colors">
          <ColorButton value={textColor} label={t('text.textColor')} onChange={(hex) => { textColor = hex; remember() }} />
          <div class="segmented" role="group" aria-label={t('text.background')}>
            {#each ['none', 'color'] as const as option (option)}
              <button
                class="btn"
                aria-pressed={background === option}
                onclick={() => {
                  background = option
                  remember()
                }}>{t(`text.background.${option}`)}</button
              >
            {/each}
          </div>
          {#if background === 'color'}
            <ColorButton value={backgroundColor} label={t('text.background')} showLabel={false} onChange={(hex) => { backgroundColor = hex; remember() }} />
          {/if}
        </div>
        {#if picture}
          <div class="preview" class:checker={background === 'none'}>
            <img src={ipc.fileUrl(picture.path)} alt={t('text.picture')} />
          </div>
          <span class="small muted">{t('text.pictureSize', { w: picture.width ?? 0, h: picture.height ?? 0 })}</span>
        {/if}
        <div class="buttons">
          <button class="btn" disabled={!result} onclick={savePicture} title={t('text.savePngTip')}>{t('text.savePng')}</button>
          <button class="btn" disabled={!result} onclick={copyPicture} title={t('text.copyPictureTip')}>{t('text.copyPicture')}</button>
        </div>
      </section>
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

  .tool[hidden] {
    display: none;
  }

  .tabs {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 6px;
  }

  .input {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-height: 0;
    padding: 16px;
  }

  .input textarea {
    flex: 1;
    min-height: 0;
    resize: none;
  }

  textarea {
    height: auto;
    padding: 10px;
    font: inherit;
    font-size: var(--fs-lg);
  }

  .center {
    display: grid;
    grid-template-rows: 1fr 260px;
    min-width: 0;
    min-height: 0;
  }

  .styles {
    overflow: auto;
    min-height: 0;
    padding: 12px 16px 24px;
  }

  .symbols {
    display: grid;
    grid-template-columns: 190px 1fr;
    min-height: 0;
  }

  .sets {
    display: flex;
    flex-direction: column;
    gap: 1px;
    overflow: auto;
    padding: 10px 8px 10px 12px;
    box-shadow: inset -1px 0 0 var(--steel-0);
  }

  .sets h3 {
    margin: 0 0 6px 4px;
  }

  .sets .blocks-head {
    margin-top: 10px;
  }

  .set {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    padding: 3px 6px;
    border: 0;
    background: none;
    color: inherit;
    text-align: start;
    cursor: pointer;
  }

  .set:hover {
    background: var(--well-2);
  }

  .set.active {
    background: var(--well-3);
    box-shadow: inset 2px 0 0 var(--hazard);
  }

  .set .count {
    color: var(--text-3);
    font-variant-numeric: tabular-nums;
  }

  .board {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }

  .keys {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(36px, 1fr));
    align-content: start;
    gap: 2px;
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 10px 12px;
  }

  .key {
    height: 36px;
    padding: 0;
    border: 0;
    background: var(--well-0);
    color: inherit;
    font-size: 20px;
    line-height: 1;
    cursor: pointer;
  }

  .key:hover {
    background: var(--well-3);
    box-shadow: inset 0 -2px 0 var(--hazard);
  }

  .key:active {
    box-shadow: var(--pressed);
  }

  .hint {
    padding: 4px 12px 8px;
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
    border: 0;
    background: var(--well-0);
    box-shadow: var(--sunken);
    color: inherit;
    text-align: start;
    cursor: pointer;
  }

  .card:hover {
    background: var(--well-2);
  }

  .cell {
    position: relative;
    display: flex;
    min-width: 0;
  }

  .cell .card {
    flex: 1;
  }

  .card.mixed {
    box-shadow: var(--sunken), inset 0 -2px 0 var(--hazard);
  }

  .mix-card {
    width: 100%;
    min-height: 44px;
  }

  .to-mix {
    position: absolute;
    top: 6px;
    inset-inline-end: 6px;
    min-width: 22px;
    height: 22px;
    padding: 0 6px;
    font-size: var(--fs-xs);
    opacity: 0;
  }

  .cell:hover .to-mix,
  .to-mix:focus-visible,
  .to-mix.on {
    opacity: 1;
  }

  .group-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 8px;
  }

  .group-head h3 {
    margin: 0;
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 2px 2px 2px 10px;
  }

  .chip .x {
    height: 22px;
    padding: 0 6px;
  }

  .card.active {
    background: var(--well-3);
    box-shadow: inset 3px 0 0 var(--hazard);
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
    /* clear of the rust that creeps in from the plate's edge */
    padding: 24px 20px 20px;
  }

  .panel > :global(*) {
    flex-shrink: 0;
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

  /* Longer words get more of the row, so none of them runs over the rivets. */
  .segmented button {
    flex: 1 1 auto;
    min-width: 0;
  }

  .small {
    font-size: var(--fs-sm);
  }

  .picture {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding-top: 12px;
    box-shadow: inset 0 1px 0 var(--steel-1), inset 0 2px 0 var(--steel-4);
  }

  .label {
    font-weight: 600;
  }

  .size {
    display: flex;
    align-items: flex-end;
    gap: 6px;
  }

  .size label {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .size .field {
    width: 100%;
  }

  .times {
    padding-bottom: 7px;
  }

  .colors {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .colors .segmented {
    flex: 1 1 auto;
  }

  .preview {
    display: grid;
    place-items: center;
    max-height: 220px;
    overflow: hidden;
    padding: 8px;
    box-shadow: var(--sunken);
  }

  /* Transparent pictures over a checkerboard, as in the other tools. */
  .preview.checker {
    background: repeating-conic-gradient(var(--surface-2) 0% 25%, var(--surface-1) 0% 50%) 0 0 / 16px 16px;
  }

  .preview img {
    max-width: 100%;
    max-height: 200px;
    object-fit: contain;
  }

  .buttons {
    display: flex;
    /* Longer words in other languages put the keys on two rows rather than out of the panel (3.3.4). */
    flex-wrap: wrap;
    gap: 8px;
  }

  .buttons .btn {
    flex: 1;
  }

  .name-row {
    display: flex;
    gap: 8px;
  }

  .name-row .field {
    flex: 1;
    min-width: 0;
  }
</style>

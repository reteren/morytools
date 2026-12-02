<!--
  Text Styler › ASCII (docs/tools/text-styler.md): a picture as characters.

    pictures (left) · the result as it will be saved (center) · settings, Copy, Save (right)

  Everything is made in Rust (`ascii_make`) a little after the settings stop
  changing. The result on screen is the PNG itself; the same call gives the
  text, so Copy text needs no second one. The settings are remembered on this
  computer, the pictures are not.

  Characters come from the sets here, the symbol board of the Styles tab, or
  any style and preset of it (the alphabet in that style). Match "Text" writes
  the Styles tab's text, as styled there, over the picture (D-111).
-->
<script lang="ts" module>
  /** A character set made elsewhere: a text style or a preset of the Styles tab. */
  export interface CharSource {
    id: string
    label: string
    chars: string
  }
</script>

<script lang="ts">
  import { save } from '@tauri-apps/plugin-dialog'
  import { onMount, type Snippet } from 'svelte'

  import AddFilesButton from '../../lib/components/AddFilesButton.svelte'
  import ColorButton from '../../lib/components/ColorButton.svelte'
  import Dropdown from '../../lib/components/Dropdown.svelte'
  import EmptyIntake from '../../lib/components/EmptyIntake.svelte'
  import ImageCanvas from '../../lib/components/ImageCanvas.svelte'
  import SawSpinner from '../../lib/components/SawSpinner.svelte'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { actionFor, isEditable, shortcutKey } from '../../lib/keys'
  import { evalNumber, numeric } from '../../lib/numeric'
  import { onFiles, screenGuard, takePending, toast, toastSaved } from '../../lib/stores/app.svelte'
  import type { AsciiFont, AsciiParams, AsciiResult, FileInfo } from '../../lib/types'
  import FontPicker from '../editor/FontPicker.svelte'
  import { SYMBOL_SETS } from './symbols'

  let {
    active,
    tabs,
    onOpen,
    styledText,
    charSources,
  }: {
    /** This tab is the one on screen. */
    active: boolean
    /** The Styles | ASCII keys. */
    tabs: Snippet
    /** Pictures arrived: the tab must come forward. */
    onOpen: () => void
    /** The Styles tab's text in its chosen style, mix or preset: what match "Text" writes. */
    styledText: string
    /** Every style and preset of the Styles tab as characters. */
    charSources: CharSource[]
  } = $props()

  const STORE_KEY = 'morytools.textStyler.ascii'
  const DEBOUNCE_MS = 150

  const ASCII = Array.from({ length: 95 }, (_, i) => String.fromCharCode(32 + i)).join('')
  const SETS = [
    { id: 'classic', chars: ' .:-=+*#%@' },
    { id: 'detailed', chars: ' .\'`^",:;Il!i><~+_-?][}{1)(|/tfjrxnuvczXYUJCLQ0OZmwqpdbkhao*#MW&8%B@$' },
    { id: 'all', chars: ASCII },
    { id: 'blocks', chars: ' ░▒▓█' },
    { id: 'halves', chars: ' ▀▄▌▐█' },
    { id: 'letters', chars: ' ABCDEFGHIJKLMNOPQRSTUVWXYZ' },
    { id: 'digits', chars: ' 0123456789' },
    { id: 'binary', chars: '01' },
    { id: 'kana', chars: ' ｱｲｳｴｵｶｷｸｹｺｻｼｽｾｿﾀﾁﾂﾃﾄﾅﾆﾇﾈﾉﾊﾋﾌﾍﾎﾏﾐﾑﾒﾓﾔﾕﾖﾗﾘﾙﾚﾛﾜﾝ' },
    { id: 'dots', chars: ' ·∘○◎◉●' },
    { id: 'squares', chars: ' ▫□▪▣■' },
    { id: 'stars', chars: ' ·˚⋆✧✦★✪✯' },
    { id: 'lines', chars: ' ─│┼═║╬█' },
    { id: 'math', chars: ' ·∶∴∷⁘⁙∰∯' },
    { id: 'cyrillic', chars: ' АБВГДЕЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯ' },
    { id: 'greek', chars: ' ΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡΣΤΥΦΧΨΩ' },
    { id: 'runes', chars: ' ᚠᚢᚦᚨᚱᚲᚷᚹᚺᚾᛁᛃᛇᛈᛉᛊᛏᛒᛖᛗᛚᛜᛞᛟ' },
  ] as const
  /** The symbol board's sets, as many as one set can take. */
  const SYMBOL_SOURCES = SYMBOL_SETS.map((s) => ({ id: `symbols:${s.id}`, setId: s.id, chars: ` ${s.symbols.join('')}` })).filter(
    (s) => s.chars.length > 2 && [...new Set(s.chars)].length <= 500,
  )
  const CUSTOM = 'custom'

  const DEFAULTS: AsciiParams = {
    columns: 120,
    size: 2048,
    font: 'Consolas',
    bold: false,
    chars: SETS[0].chars,
    spaces: true,
    match: 'shape',
    brightness: 0,
    contrast: 0,
    invert: false,
    dither: false,
    edges: 0,
    fontSize: 12,
    lineHeight: 1,
    letterSpacing: 0,
    margin: 1,
    colorBy: 'one',
    color: [255, 255, 255],
    background: [0, 0, 0],
    text: '',
    cutout: 0,
  }

  type NumberKey = 'size' | 'brightness' | 'contrast' | 'edges' | 'fontSize' | 'lineHeight' | 'letterSpacing' | 'margin' | 'cutout'

  let items = $state<FileInfo[]>([])
  let selected = $state(0)
  const loaded = load()
  let p = $state<AsciiParams>(loaded)
  /** The background's colour while the background is off. */
  let backgroundColor = $state(hex(loaded.background ?? [0, 0, 0]))
  let fonts = $state<AsciiFont[]>([])
  /** A font under the pointer in the list. */
  let previewFont = $state<string | null>(null)
  let result = $state<{ source: string; key: string; art: AsciiResult } | null>(null)
  let error = $state<string | null>(null)
  let working = $state(false)
  let job: string | null = null
  let timer: ReturnType<typeof setTimeout> | null = null

  const current = $derived<FileInfo | undefined>(items[selected])
  const families = $derived(fonts.map((f) => f.family))
  const mono = $derived(fonts.find((f) => f.family === p.font)?.mono ?? true)
  /** Every character set, in the order of the list. */
  const sources = $derived([
    ...SETS.map((s) => ({ id: s.id as string, label: t(`ascii.set.${s.id}`), chars: s.chars as string, divider: false })),
    ...SYMBOL_SOURCES.map((s, i) => ({
      id: s.id,
      label: t('ascii.from.symbols', { name: t(`text.symbols.set.${s.setId}`) }),
      chars: s.chars,
      divider: i === 0,
    })),
    ...charSources.map((s, i) => ({ ...s, chars: ` ${s.chars}`, divider: i === 0 })),
  ])
  /** The set last chosen: a preset made from one style has that style's characters. */
  let picked = $state('')
  const setId = $derived(
    sources.find((s) => s.id === picked && s.chars === p.chars)?.id ?? sources.find((s) => s.chars === p.chars)?.id ?? CUSTOM,
  )
  const braille = $derived(p.match === 'braille')
  const written = $derived(p.match === 'text')
  const params = $derived<AsciiParams>({
    ...$state.snapshot(p),
    font: previewFont ?? p.font,
    text: written ? styledText : '',
  })
  const key = $derived(current ? JSON.stringify([current.path, params]) : '')
  /** What is on screen belongs to the chosen picture (its settings may still be catching up). */
  const shown = $derived(result && result.source === current?.path ? result.art : null)
  /** …and is exactly what the settings say: only that is saved or copied. */
  const ready = $derived(!!shown && result?.key === key && !error)

  function load(): AsciiParams {
    try {
      const raw: unknown = JSON.parse(localStorage.getItem(STORE_KEY) ?? 'null')
      if (!raw || typeof raw !== 'object') return structuredClone(DEFAULTS)
      const out: Record<string, unknown> = structuredClone(DEFAULTS) as unknown as Record<string, unknown>
      for (const [k, fallback] of Object.entries(DEFAULTS)) {
        const v = (raw as Record<string, unknown>)[k]
        const colour = Array.isArray(v) && v.length === 3 && v.every((c) => Number.isInteger(c) && c >= 0 && c <= 255)
        if (k === 'color' || k === 'background') {
          if (colour || (k === 'background' && v === null)) out[k] = v
        } else if (k === 'match') {
          // Tone is gone (D-113): what was by tone is now by shape.
          if (v === 'shape' || v === 'braille' || v === 'text') out[k] = v
        } else if (k === 'text') {
          // Comes from the Styles tab, never from here.
        } else if (k === 'colorBy') {
          if (v === 'one' || v === 'picture') out[k] = v
        } else if (typeof v === typeof fallback && (typeof v !== 'number' || Number.isFinite(v))) out[k] = v
      }
      return out as unknown as AsciiParams
    } catch {
      return structuredClone(DEFAULTS)
    }
  }

  $effect(() => {
    const raw = JSON.stringify(p)
    try {
      localStorage.setItem(STORE_KEY, raw)
    } catch {
      // Remembering is a convenience.
    }
  })

  function hex(c: readonly [number, number, number]): string {
    return `#${c.map((v) => v.toString(16).padStart(2, '0')).join('')}`
  }

  function rgb(h: string): [number, number, number] {
    const n = parseInt(h.slice(1), 16)
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255]
  }

  function reset(): void {
    p = structuredClone(DEFAULTS)
    backgroundColor = hex(DEFAULTS.background!)
  }

  // ---- files ------------------------------------------------------------------------

  function add(files: FileInfo[]): void {
    const usable = files.filter((f) => (f.kind === 'image' || f.kind === 'animated') && f.width !== null)
    for (const f of files) if (!usable.includes(f)) toast(t('files.unsupported', { name: f.name, ext: f.ext }))
    if (usable.length === 0) return
    const fresh = usable.filter((f) => !items.some((i) => i.path === f.path))
    items = [...items, ...fresh]
    const last = usable[usable.length - 1]!
    selected = items.findIndex((i) => i.path === (fresh[0] ?? last).path)
    onOpen()
  }

  function removeItem(i: number): void {
    items = items.filter((_, k) => k !== i)
    if (selected > i || selected >= items.length) selected = Math.max(0, selected - 1)
  }

  // ---- making -----------------------------------------------------------------------

  $effect(() => {
    const want = key
    if (timer) clearTimeout(timer)
    timer = null
    if (!want || !active) return
    if (result?.key === want) {
      // Back at what is on screen: drop the run that is making something else.
      if (job) void ipc.cancelJob(job)
      job = null
      working = false
      error = null
      return
    }
    timer = setTimeout(() => void make(want), DEBOUNCE_MS)
  })

  async function make(want: string): Promise<void> {
    const source = current?.path
    if (!source) return
    if (job) void ipc.cancelJob(job)
    const id = ipc.newJobId('text-styler')
    job = id
    working = true
    try {
      const art = await ipc.asciiMake(id, source, params, 'png')
      if (job !== id) return
      result = { source, key: want, art }
      error = null
    } catch (e) {
      const err = ipc.asMoryError(e)
      if (job === id && err.code !== 'cancelled') error = errorText(err)
    } finally {
      if (job === id) {
        job = null
        working = false
      }
    }
  }

  // ---- out --------------------------------------------------------------------------

  async function copyText(): Promise<void> {
    if (!shown || !ready) return
    try {
      await ipc.copyTextToClipboard(shown.text)
      toast(t('text.copied'))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function copyPicture(): Promise<void> {
    if (!shown || !ready) return
    try {
      await ipc.copyImageToClipboard(shown.path)
      toast(t('text.copied'))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  async function saveAs(ext: 'png' | 'txt' | 'html'): Promise<void> {
    const file = current
    if (!file || !shown || !ready) return
    const made = shown
    const settings = params
    try {
      const dest = await save({
        defaultPath: `${file.name.replace(/\.[^.]+$/, '')}_ascii.${ext}`,
        filters: [{ name: ext.toUpperCase(), extensions: [ext] }],
      })
      if (!dest) return
      const art = ext === 'png' ? made : await ipc.asciiMake(ipc.newJobId('text-styler'), file.path, settings, ext)
      toastSaved(await ipc.saveResultTo(art.path, dest))
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  /** Hidden tools stay mounted (D-053): keys belong to the one on screen. */
  const onScreen = screenGuard()

  function onKey(e: KeyboardEvent): void {
    if (!active || !onScreen() || e.defaultPrevented) return
    const ctrl = (e.ctrlKey || e.metaKey) && !e.altKey
    const k = shortcutKey(e)
    if (ctrl && !e.shiftKey && k === 's') {
      e.preventDefault()
      void saveAs('png')
    } else if (ctrl && e.shiftKey && k === 'c') {
      e.preventDefault()
      void copyText()
    } else if (!isEditable(e.target) && actionFor(e) === 'copy') {
      e.preventDefault()
      void copyPicture()
    }
  }

  onMount(() => {
    const off = onFiles(add)
    add(takePending())
    void ipc.asciiFonts().then((list) => (fonts = list), () => {})
    return () => {
      off()
      if (timer) clearTimeout(timer)
      if (job) void ipc.cancelJob(job)
    }
  })
</script>

<svelte:window onkeydown={onKey} />

{#snippet slider(label: string, name: NumberKey, min: number, max: number, step: number, tip: string | undefined = undefined)}
  <div class="opt" title={tip}>
    <label class="row-head small">
      {label}
      <input
        class="field num"
        type="text"
        inputmode="numeric"
        use:numeric
        {min}
        {max}
        {step}
        value={p[name]}
        onchange={(e) => {
          const n = evalNumber(e.currentTarget.value)
          if (Number.isFinite(n)) p[name] = Math.round(Math.min(max, Math.max(min, n)) / step) * step
          p[name] = Math.round(p[name] * 100) / 100
          e.currentTarget.value = String(p[name])
        }}
      />
    </label>
    <input type="range" aria-label={label} {min} {max} {step} value={p[name]} oninput={(e) => (p[name] = e.currentTarget.valueAsNumber)} />
  </div>
{/snippet}

<div class="ascii" hidden={!active}>
  <!-- pictures -->
  <aside class="files well beam-r">
    {#each items as item, i (item.path)}
      <div class="file" class:active={i === selected}>
        <button class="pick" onclick={() => (selected = i)}>
          <img src={ipc.fileUrl(item.path)} alt="" />
          <span class="meta">
            <span class="fname">{item.name}</span>
            <span class="small muted">{item.width} × {item.height}</span>
          </span>
        </button>
        <button class="btn ghost x" title={t('files.remove')} aria-label={t('files.remove')} onclick={() => removeItem(i)}>×</button>
      </div>
    {/each}
    {#if items.length > 0}<AddFilesButton />{/if}
  </aside>

  <!-- the result -->
  <main class="stage well">
    {#if !current}
      <div class="empty"><EmptyIntake /></div>
    {:else}
      {#if shown}
        <ImageCanvas
          path={shown.path}
          width={shown.width}
          height={shown.height}
          fitKey={`${current.path}|${shown.width}x${shown.height}`}
          leftPans
        />
      {/if}
      {#if working && !shown}<div class="empty"><SawSpinner /></div>{/if}
      {#if error}<p class="error-text note plate">{error}</p>{/if}
    {/if}
  </main>

  <!-- settings -->
  <aside class="panel plate rusted beam-l">
    {@render tabs()}

    <div class="settings">
      <button class="btn" onclick={reset}>{t('ascii.reset')}</button>
      <div class="opt">
        <span class="small">{t('ascii.match')}</span>
        <div class="segmented match" role="group" aria-label={t('ascii.match')}>
          {#each ['shape', 'braille', 'text'] as const as option (option)}
            <button class="btn" aria-pressed={p.match === option} title={t(`ascii.match.${option}Tip`)} onclick={() => (p.match = option)}
              >{t(`ascii.match.${option}`)}</button
            >
          {/each}
        </div>
      </div>

      {#if written}
        <div class="opt">
          <span class="small">{t('ascii.text')}</span>
          <p class="written well small">{styledText}</p>
          <span class="small muted">{t('ascii.textTip')}</span>
        </div>
      {:else if !braille}
        <div class="opt">
          <span class="small">{t('ascii.chars')}</span>
          <Dropdown
            label={t('ascii.chars')}
            value={setId}
            options={[
              ...sources.map((s) => ({ value: s.id, label: s.label, divider: s.divider })),
              { value: CUSTOM, label: t('ascii.set.custom'), divider: true },
            ]}
            onChange={(id) => {
              const set = sources.find((s) => s.id === id)
              if (set) {
                picked = set.id
                p.chars = set.chars
              }
            }}
          />
          <textarea class="field chars" rows="2" spellcheck="false" aria-label={t('ascii.chars')} title={t('ascii.charsTip')} bind:value={p.chars}></textarea>
          <label class="check small"><input type="checkbox" bind:checked={p.spaces} /> {t('ascii.spaces')}</label>
        </div>
      {/if}

      {#if !braille}

        <div class="opt">
          <span class="small">{t('ascii.font')}</span>
          <div class="font">
            <FontPicker value={p.font} fonts={families} floating onPick={(f) => (p.font = f)} onPreview={(f) => (previewFont = f)} />
            <label class="check small"><input type="checkbox" bind:checked={p.bold} /> {t('ascii.bold')}</label>
          </div>
          {#if !mono}<span class="small muted">{t('ascii.notMono')}</span>{/if}
        </div>
      {/if}

      {@render slider(t('ascii.charSize'), 'fontSize', 4, 96, 1, t('ascii.charSizeTip'))}
      {@render slider(t('ascii.lineHeight'), 'lineHeight', 0.5, 2, 0.05)}
      {@render slider(t('ascii.letterSpacing'), 'letterSpacing', -0.3, 1, 0.05)}
      {@render slider(t('ascii.margin'), 'margin', 0, 4, 0.5)}

      {@render slider(t('ascii.brightness'), 'brightness', -100, 100, 1)}
      {@render slider(t('ascii.contrast'), 'contrast', -100, 100, 1)}
      {#if !braille && !written}{@render slider(t('ascii.edges'), 'edges', 0, 100, 1, t('ascii.edgesTip'))}{/if}
      {@render slider(t('ascii.cutout'), 'cutout', 0, 100, 1, t('ascii.cutoutTip'))}
      <label class="check small"><input type="checkbox" bind:checked={p.invert} /> {t('ascii.invert')}</label>
      {#if p.match !== 'shape'}
        <label class="check small"><input type="checkbox" bind:checked={p.dither} /> {t('ascii.dither')}</label>
      {/if}

      <div class="opt">
        <span class="small">{t('ascii.color')}</span>
        <div class="colors">
          <div class="segmented" role="group" aria-label={t('ascii.color')}>
            {#each ['one', 'picture'] as const as option (option)}
              <button class="btn" aria-pressed={p.colorBy === option} onclick={() => (p.colorBy = option)}>{t(`ascii.color.${option}`)}</button>
            {/each}
          </div>
          {#if p.colorBy === 'one'}
            <ColorButton value={hex(p.color)} label={t('ascii.color')} showLabel={false} onChange={(h) => (p.color = rgb(h))} />
          {/if}
        </div>
      </div>
      <div class="opt">
        <span class="small">{t('text.background')}</span>
        <div class="colors">
          <div class="segmented" role="group" aria-label={t('text.background')}>
            {#each ['none', 'color'] as const as option (option)}
              <button
                class="btn"
                aria-pressed={(p.background === null) === (option === 'none')}
                onclick={() => (p.background = option === 'none' ? null : rgb(backgroundColor))}>{t(`text.background.${option}`)}</button
              >
            {/each}
          </div>
          {#if p.background !== null}
            <ColorButton
              value={backgroundColor}
              label={t('text.background')}
              showLabel={false}
              onChange={(h) => {
                backgroundColor = h
                p.background = rgb(h)
              }}
            />
          {/if}
        </div>
      </div>
      {@render slider(t('ascii.pictureSize'), 'size', 256, 8192, 1, t('ascii.pictureSizeTip'))}
    </div>

    <div class="actions">
      {#if shown}
        <span class="small muted">{t('ascii.size', { columns: shown.columns, rows: shown.rows, w: shown.width, h: shown.height })}</span>
        {#if shown.fontSize < p.fontSize}
          <span class="small muted">{t('ascii.fontFitted', { size: shown.fontSize })}</span>
        {/if}
      {/if}
      <button class="btn primary" disabled={!ready} onclick={copyText} title={t('text.copyTip')}>{t('ascii.copy')}</button>
      <div class="buttons">
        <button class="btn" disabled={!ready} onclick={() => saveAs('png')} title={t('text.savePngTip')}>{t('text.savePng')}</button>
        <button class="btn" disabled={!ready} onclick={copyPicture} title={t('text.copyPictureTip')}>{t('text.copyPicture')}</button>
        <button class="btn" disabled={!ready} onclick={() => saveAs('txt')}>{t('ascii.saveTxt')}</button>
        <button class="btn" disabled={!ready} onclick={() => saveAs('html')}>{t('ascii.saveHtml')}</button>
      </div>
    </div>
  </aside>
</div>

<style>
  .ascii {
    display: grid;
    grid-template-columns: 220px 1fr 320px;
    height: 100%;
    min-height: 0;
  }

  .ascii[hidden] {
    display: none;
  }

  .files {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-height: 0;
    overflow: auto;
    padding: 10px;
  }

  .file {
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 4px;
  }

  .file.active {
    background: var(--well-3);
    box-shadow: inset 2px 0 0 var(--hazard);
  }

  .pick {
    display: flex;
    flex: 1;
    align-items: center;
    gap: 8px;
    min-width: 0;
    padding: 0;
    border: 0;
    background: none;
    color: inherit;
    text-align: start;
    cursor: pointer;
  }

  .pick img {
    width: 40px;
    height: 40px;
    object-fit: cover;
  }

  .meta {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .fname {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--fs-sm);
  }

  .x {
    height: 26px;
    padding: 0 8px;
  }

  .stage {
    position: relative;
    min-width: 0;
    min-height: 0;
  }

  .empty {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    pointer-events: none;
  }

  .empty > :global(*) {
    pointer-events: auto;
  }

  .note {
    position: absolute;
    right: 16px;
    bottom: 16px;
    left: 16px;
    margin: 0;
    padding: 8px 12px;
    font-size: var(--fs-sm);
  }

  .panel {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-height: 0;
    /* clear of the rust that creeps in from the plate's edge */
    padding: 24px 20px 20px;
  }

  .settings {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 14px;
    min-height: 0;
    overflow: auto;
    padding-inline-end: 6px;
  }

  .settings > :global(*) {
    flex-shrink: 0;
  }

  .opt {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .row-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .num {
    width: 64px;
    height: 24px;
    padding: 0 6px;
    text-align: end;
  }

  .written {
    max-height: 72px;
    margin: 0;
    overflow: auto;
    padding: 8px;
    overflow-wrap: anywhere;
    white-space: pre-wrap;
  }

  .chars {
    height: auto;
    padding: 8px;
    resize: vertical;
    font-family: var(--font-mono);
  }

  .font {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .check {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .segmented {
    display: flex;
    gap: 4px;
  }

  .segmented button {
    flex: 1 1 auto;
    min-width: 0;
  }

  /* Three equal keys in one row of the settings column. */
  .segmented.match {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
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

  .small {
    font-size: var(--fs-sm);
  }

  .actions {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .buttons {
    display: flex;
    /* Long words put the keys on more rows rather than out of the panel. */
    flex-wrap: wrap;
    gap: 8px;
  }

  .buttons .btn {
    flex: 1 1 auto;
  }
</style>

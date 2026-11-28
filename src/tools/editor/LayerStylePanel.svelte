<!--
  The Layer Style dialog's body (author, 2026-11-26: "параметры наложения …
  всё то же самое, что в фотошопе"; D-093): the list of Styles, Blending
  Options and the ten effects on the left (a "+" adds another instance of
  those Photoshop allows several of), the chosen page in the middle, OK,
  Cancel, New Style and Preview on the right. Every change goes out through
  `onStyle` as a new object; EditorTool shows it on the canvas while Preview
  is on and makes one History step on OK.
-->
<script lang="ts">
  import { open as openDialog } from '@tauri-apps/plugin-dialog'
  import AngleDial from '../../lib/components/AngleDial.svelte'
  import ColorButton from '../../lib/components/ColorButton.svelte'
  import Dropdown from '../../lib/components/Dropdown.svelte'
  import Icon from '../../lib/components/Icon.svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import GradientEditor from './GradientEditor.svelte'
  import { BLEND_GROUPS, type Blend } from './core/doc.svelte'
  import type { Gradient } from './core/gradient'
  import {
    CONTOURS,
    EFFECT_KINDS,
    FULL_RANGE,
    MULTI_KINDS,
    cloneStyle,
    contourAt,
    emptyStyle,
    newEffect,
    styleSpec,
    nextUid,
    type BlendRange,
    type Contour,
    type Effect,
    type EffectKind,
    type GlobalLight,
    type GradientFill,
    type LayerStyle,
  } from './core/layerstyle'

  let {
    style,
    blend,
    opacity,
    light,
    page,
    preview,
    onStyle,
    onBlend,
    onOpacity,
    onLight,
    onPage,
    onPreview,
    onOk,
    onCancel,
  }: {
    style: LayerStyle
    blend: Blend
    /** 0..1. */
    opacity: number
    light: GlobalLight
    /** `styles`, `blending`, `fx:<uid>`, `contour:<uid>` or `texture:<uid>`. */
    page: string
    preview: boolean
    onStyle: (next: LayerStyle) => void
    onBlend: (next: Blend) => void
    onOpacity: (next: number) => void
    onLight: (next: GlobalLight) => void
    onPage: (next: string) => void
    onPreview: (on: boolean) => void
    onOk: () => void
    onCancel: () => void
  } = $props()

  const blendOptions = $derived(BLEND_GROUPS.flatMap((group, gi) => group.map((b, i) => ({ value: b, label: t(`editor.blendMode.${b}`), divider: gi > 0 && i === 0 }))))

  // ---- the list ---------------------------------------------------------------------

  type ListRow = { kind: EffectKind; effect: Effect | null; first: boolean; sub?: 'contour' | 'texture' }
  const listRows = $derived.by(() => {
    const out: ListRow[] = []
    for (const kind of EFFECT_KINDS) {
      const items = style.effects.filter((e) => e.kind === kind)
      if (items.length === 0) out.push({ kind, effect: null, first: true })
      else items.forEach((e, i) => out.push({ kind, effect: e, first: i === 0 }))
      if (kind === 'bevelEmboss') {
        const b = items[0] ?? null
        out.push({ kind, effect: b, first: false, sub: 'contour' }, { kind, effect: b, first: false, sub: 'texture' })
      }
    }
    return out
  })

  const selected = $derived(page.includes(':') ? style.effects.find((e) => e.uid === Number(page.split(':')[1])) ?? null : null)

  function replace(effects: Effect[]): void {
    onStyle({ ...style, effects })
  }

  function edit(uid: number, patch: Partial<Effect>): void {
    replace(style.effects.map((e) => (e.uid === uid ? ({ ...e, ...patch } as Effect) : e)))
  }

  /** A new instance of `kind`, placed above the existing ones of that kind (the top one is first). */
  function add(kind: EffectKind, from: Effect | null = null): Effect {
    const fx = from ? ({ ...structuredClone($state.snapshot(from)), uid: nextUid(), enabled: true } as Effect) : newEffect(kind)
    const at = style.effects.findIndex((e) => e.kind === kind)
    const effects = [...style.effects]
    if (from) effects.splice(effects.indexOf(from), 0, fx)
    else if (at >= 0) effects.splice(at, 0, fx)
    else effects.push(fx)
    replace(effects)
    return fx
  }

  function choose(row: ListRow): void {
    if (row.sub) {
      const b = (row.effect ?? add('bevelEmboss')) as Extract<Effect, { kind: 'bevelEmboss' }>
      onPage(`${row.sub}:${b.uid}`)
      return
    }
    const e = row.effect ?? add(row.kind)
    onPage(`fx:${e.uid}`)
  }

  function toggle(row: ListRow, on: boolean): void {
    if (row.sub) {
      const b = (row.effect ?? add('bevelEmboss')) as Extract<Effect, { kind: 'bevelEmboss' }>
      edit(b.uid, row.sub === 'contour' ? { contourOn: on, enabled: on || b.enabled } : { textureOn: on, enabled: on || b.enabled })
      onPage(`${row.sub}:${b.uid}`)
      return
    }
    if (!row.effect) {
      onPage(`fx:${add(row.kind).uid}`)
      return
    }
    edit(row.effect.uid, { enabled: on })
  }

  /** Delete on the list: the chosen effect goes (the up, down and bin keys are gone, author 3.3.0). */
  function remove(): void {
    const e = selected
    if (!e) return
    replace(style.effects.filter((x) => x !== e))
    onPage('blending')
  }

  // ---- dragging instances into order (author, 3.3.0: "перетаскивание сделай по зажатию лкм") ----

  /** The row being dragged and the row of its kind it would land before or after. */
  let drag = $state<{ uid: number; over: number | null; after: boolean } | null>(null)

  /**
   * The left button held on an effect's row and moved: the row follows among the instances of
   * its kind, as in Photoshop (the order between kinds is the order they are drawn in).
   */
  function pressRow(e: PointerEvent, row: ListRow): void {
    const fx = row.effect
    if (e.button !== 0 || !fx || row.sub || !MULTI_KINDS.has(row.kind)) return
    if ((e.target as Element).closest('input, .fx-plus')) return
    if (style.effects.filter((x) => x.kind === fx.kind).length < 2) return
    const y0 = e.clientY
    let moved = false
    const follow = (ev: PointerEvent): void => {
      if (!moved && Math.abs(ev.clientY - y0) < 4) return
      moved = true
      const under = document.elementFromPoint(ev.clientX, ev.clientY)
      const el = under?.closest<HTMLElement>('[data-fx]')
      const target = el ? style.effects.find((x) => x.uid === Number(el.dataset.fx)) : undefined
      if (!el || !target || target.kind !== fx.kind) {
        // Between rows or over another kind the last place holds; out of the list, none.
        drag = under?.closest('.fx-list') && drag ? drag : { uid: fx.uid, over: null, after: false }
        return
      }
      const box = el.getBoundingClientRect()
      drag = { uid: fx.uid, over: target.uid, after: ev.clientY > box.top + box.height / 2 }
    }
    const done = (): void => {
      window.removeEventListener('pointermove', follow)
      window.removeEventListener('pointerup', done)
      window.removeEventListener('pointercancel', done)
      const d = drag
      drag = null
      if (moved && d && d.over !== null && d.over !== d.uid) place(d.uid, d.over, d.after)
    }
    window.addEventListener('pointermove', follow)
    window.addEventListener('pointerup', done)
    window.addEventListener('pointercancel', done)
  }

  /** Puts instance `uid` before (or after) instance `over` of the same kind. */
  function place(uid: number, over: number, after: boolean): void {
    const fx = style.effects.find((x) => x.uid === uid)
    if (!fx) return
    const same = style.effects.filter((x) => x.kind === fx.kind && x !== fx)
    const at = same.findIndex((x) => x.uid === over)
    if (at < 0) return
    same.splice(at + (after ? 1 : 0), 0, fx)
    // The kind's instances keep their slots in the list, in the new order.
    let k = 0
    replace(style.effects.map((x) => (x.kind === fx.kind ? same[k++]! : x)))
  }

  // ---- angles ---------------------------------------------------------------------------

  /** Photoshop's angle (counter-clockwise, 0° right) on the dial (clockwise, 0° right). */
  const toDial = (a: number): number => (((360 - Math.round(a)) % 360) + 360) % 360
  const fromDial = (d: number): number => {
    const a = (360 - d) % 360
    return a > 180 ? a - 360 : a
  }

  // ---- patterns -------------------------------------------------------------------------

  let patterns = $state<{ id: string; name: string }[]>([])
  let swatches = $state<Record<string, string>>({})
  let picking = $state<string | null>(null)

  $effect(() => {
    void ipc.editorPatterns().then((list) => (patterns = list)).catch(() => {})
  })

  /** Swatches asked for already (plain, not state: the template calls `swatch`). */
  const requested = new Set<string>()

  /** A data URL of the pattern `id`, made once; empty until it has come. */
  function swatch(id: string): string {
    if (!id) return ''
    if (!requested.has(id)) {
      requested.add(id)
      // State changes only when the picture comes, never while the page is drawn.
      void ipc
        .editorPatternRaw(id)
        .then((img) => {
          const c = document.createElement('canvas')
          c.width = img.width
          c.height = img.height
          c.getContext('2d')!.putImageData(img, 0, 0)
          swatches[id] = c.toDataURL()
        })
        .catch(() => {})
    }
    return swatches[id] ?? ''
  }

  async function pickPatternFile(set: (id: string) => void): Promise<void> {
    const chosen = await openDialog({ multiple: false, filters: [{ name: t('editor.fx.picture'), extensions: ['png', 'jpg', 'jpeg', 'webp', 'bmp', 'gif', 'tif', 'tiff', 'psd'] }] })
    if (typeof chosen === 'string') {
      set(`file:${chosen}`)
      picking = null
    }
  }

  // ---- contours and gradients -----------------------------------------------------------

  let contourOpen = $state<string | null>(null)
  let gradientOpen = $state<number | null>(null)

  function contourPath(c: Contour): string {
    const pts: string[] = []
    for (let i = 0; i <= 32; i++) {
      const x = i / 32
      pts.push(`${(x * 30 + 1).toFixed(1)},${(31 - contourAt(c, x) * 30).toFixed(1)}`)
    }
    return `M${pts.join('L')}`
  }

  function gradientCss(g: Gradient): string {
    const stops = [...g.colorStops].sort((a, b) => a.position - b.position)
    if (stops.length === 0) return 'var(--well-0)'
    return `linear-gradient(90deg, ${stops.map((s) => `rgb(${s.color.join(',')}) ${(s.position * 100).toFixed(1)}%`).join(', ')})`
  }

  // ---- Blend If -------------------------------------------------------------------------

  let blendIfChannel = $state(0)
  const CHANNEL_TRACK = ['linear-gradient(90deg, #000, #fff)', 'linear-gradient(90deg, #000, #f00)', 'linear-gradient(90deg, #000, #0f0)', 'linear-gradient(90deg, #000, #00f)']

  function rangeOf(side: 0 | 1): BlendRange {
    return style.blendIf[blendIfChannel]?.[side] ?? FULL_RANGE
  }

  function setRange(side: 0 | 1, r: BlendRange): void {
    const all = Array.from({ length: Math.max(style.blendIf.length, blendIfChannel + 1) }, (_, i) => style.blendIf[i] ?? ([FULL_RANGE, FULL_RANGE] as [BlendRange, BlendRange]))
    const pair: [BlendRange, BlendRange] = [...all[blendIfChannel]!] as [BlendRange, BlendRange]
    pair[side] = r
    all[blendIfChannel] = pair
    onStyle({ ...style, blendIf: all })
  }

  /** Drags one end of a Blend If bar: a whole point, or with Alt one half of it (a split point). */
  function dragRange(e: PointerEvent, side: 0 | 1, end: 'black' | 'white', half: 0 | 1 | null): void {
    const track = (e.currentTarget as HTMLElement).closest('.bif-track') as HTMLElement
    const box = track.getBoundingClientRect()
    const split = e.altKey
    const start = rangeOf(side)
    const move = (ev: PointerEvent): void => {
      const v = Math.round(Math.max(0, Math.min(255, ((ev.clientX - box.left) / box.width) * 255)))
      const r: BlendRange = [...start] as BlendRange
      if (end === 'black') {
        if (split || half !== null) r[half ?? (v < start[0] ? 0 : 1)] = v
        else r[0] = r[1] = v
        r[0] = Math.min(r[0], r[1])
        r[1] = Math.min(Math.max(r[1], r[0]), r[2])
      } else {
        if (split || half !== null) r[half !== null ? 2 + half : v > start[3] ? 3 : 2] = v
        else r[2] = r[3] = v
        r[3] = Math.max(r[3], r[2])
        r[2] = Math.max(Math.min(r[2], r[3]), r[1])
      }
      setRange(side, r)
    }
    const up = (): void => {
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', up)
    }
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', up)
    e.preventDefault()
  }

  // ---- styles ---------------------------------------------------------------------------

  const STORE = 'morytools.editor.layerStyles'
  let saved = $state<{ name: string; style: LayerStyle }[]>(load())
  let naming = $state<string | null>(null)

  function load(): { name: string; style: LayerStyle }[] {
    try {
      const v = JSON.parse(localStorage.getItem(STORE) ?? '[]')
      return Array.isArray(v) ? v.filter((x) => x && typeof x.name === 'string' && x.style) : []
    } catch {
      return []
    }
  }

  function keep(): void {
    localStorage.setItem(STORE, JSON.stringify($state.snapshot(saved)))
  }

  function preset(build: () => Effect[]): LayerStyle {
    return { ...emptyStyle(), effects: build() }
  }

  function fx(kind: EffectKind, patch: Record<string, unknown> = {}): Effect {
    return { ...newEffect(kind), ...patch } as Effect
  }

  const BUILT_IN: { name: string; style: () => LayerStyle }[] = [
    { name: 'shadow', style: () => preset(() => [fx('dropShadow', { distance: 8, size: 10 })]) },
    { name: 'outline', style: () => preset(() => [fx('stroke', { size: 3, color: '#000000' })]) },
    { name: 'glow', style: () => preset(() => [fx('outerGlow', { size: 18, opacity: 90 })]) },
    { name: 'emboss', style: () => preset(() => [fx('bevelEmboss', { size: 8, soften: 2 }), fx('dropShadow', { distance: 3, size: 6, opacity: 50 })]) },
    { name: 'pillow', style: () => preset(() => [fx('bevelEmboss', { style: 'pillow', size: 6, depth: 150 })]) },
    { name: 'neon', style: () => preset(() => [fx('stroke', { size: 2, position: 'center', color: '#ffffff' }), fx('innerGlow', { color: '#00e5ff', size: 6 }), fx('outerGlow', { color: '#00e5ff', size: 20, opacity: 100 })]) },
    { name: 'glass', style: () => preset(() => [fx('bevelEmboss', { size: 12, depth: 200, soften: 4 }), fx('innerShadow', { distance: 2, size: 8, opacity: 40 }), fx('dropShadow', { distance: 6, size: 12, opacity: 40 })]) },
    { name: 'stamp', style: () => preset(() => [fx('patternOverlay', { pattern: 'builtin:noise', blend: 'multiply', opacity: 60 }), fx('innerShadow', { distance: 1, size: 3, opacity: 60 })]) },
  ]

  function apply(s: LayerStyle): void {
    const next = cloneStyle(s)
    onStyle({ ...next, fillOpacity: style.fillOpacity, blendIf: style.blendIf, channels: style.channels })
  }

  function saveNew(): void {
    const name = (naming ?? '').trim()
    if (!name) return
    saved = [...saved.filter((s) => s.name !== name), { name, style: $state.snapshot(style) as LayerStyle }]
    asked.delete(`s:${name}`)
    keep()
    naming = null
    // The new preset in sight at once (author, 3.3.0: "я создал пресет и ничего не появилось").
    onPage('styles')
  }

  function forget(name: string): void {
    saved = saved.filter((s) => s.name !== name)
    keep()
  }

  /** Reset to Default: the effect's factory settings, on or off as it was. */
  function resetPage(e: Effect): void {
    const fresh = newEffect(e.kind)
    edit(e.uid, { ...fresh, uid: e.uid, enabled: e.enabled } as Partial<Effect>)
  }

  // ---- style swatches: a sample square drawn with a style, by Rust as the canvas is -------

  const SAMPLE = 56
  const sample = (() => {
    const back = new Uint8ClampedArray(SAMPLE * SAMPLE * 4).fill(255)
    const layer = new Uint8ClampedArray(SAMPLE * SAMPLE * 4)
    const m = 13
    for (let y = m; y < SAMPLE - m; y++) {
      for (let x = m; x < SAMPLE - m; x++) {
        const i = (y * SAMPLE + x) * 4
        layer[i] = layer[i + 1] = layer[i + 2] = 190
        layer[i + 3] = 255
      }
    }
    return { back, layer }
  })()

  /** `s` on the sample square, as a data URL. */
  async function drawSwatch(s: LayerStyle): Promise<string> {
    const pixels = await ipc.editorStyleRaw(ipc.newJobId('editor'), {
      x: 0,
      y: 0,
      width: SAMPLE,
      height: SAMPLE,
      backdrop: sample.back,
      layer: sample.layer,
      spec: styleSpec($state.snapshot(s) as LayerStyle, 'normal', 1, $state.snapshot(light) as GlobalLight),
    })
    const c = document.createElement('canvas')
    c.width = SAMPLE
    c.height = SAMPLE
    c.getContext('2d')!.putImageData(new ImageData(new Uint8ClampedArray(pixels), SAMPLE, SAMPLE), 0, 0)
    return c.toDataURL()
  }

  /** The style as it stands, under Preview (as Photoshop's square); redrawn a moment after a change. */
  let current = $state('')
  $effect(() => {
    const s = style
    void light.angle
    void light.altitude
    const timer = setTimeout(() => {
      void drawSwatch(s).then((url) => (current = url)).catch(() => {})
    }, 120)
    return () => clearTimeout(timer)
  })

  /** Swatches of the Styles page, by name. */
  let thumbs = $state<Record<string, string>>({})
  /** Swatches asked for (plain: the effect below must not wake on its own answers). */
  const asked = new Set<string>()
  $effect(() => {
    if (page !== 'styles') return
    const want: [string, LayerStyle][] = [['none', emptyStyle()], ...BUILT_IN.map((p) => [`b:${p.name}`, p.style()] as [string, LayerStyle]), ...saved.map((s) => [`s:${s.name}`, s.style] as [string, LayerStyle])]
    for (const [key, s] of want) {
      if (asked.has(key)) continue
      asked.add(key)
      void drawSwatch(s).then((url) => (thumbs[key] = url)).catch(() => asked.delete(key))
    }
  })

  const label = (row: ListRow): string => (row.sub ? t(`editor.fx.${row.sub}`) : t(`editor.fx.kind.${row.kind}`))
</script>

{#snippet num(text: string, value: number, min: number, max: number, set: (v: number) => void, unit = '', step = 1)}
  <label class="f-row">
    <span class="f-label">{text}</span>
    <input type="range" {min} {max} {step} {value} oninput={(e) => set(Number(e.currentTarget.value))} />
    <input class="field f-num" type="number" {min} {max} {step} {value} onchange={(e) => set(Math.min(max, Math.max(min, Number(e.currentTarget.value) || 0)))} />
    <span class="f-unit muted">{unit}</span>
  </label>
{/snippet}

{#snippet chk(text: string, value: boolean, set: (v: boolean) => void)}
  <label class="f-check"><input type="checkbox" checked={value} onchange={(e) => set(e.currentTarget.checked)} />{text}</label>
{/snippet}

{#snippet blendRow(value: Blend, set: (v: Blend) => void, color: string | null = null, setColor: ((c: string) => void) | null = null)}
  <div class="f-row">
    <span class="f-label">{t('editor.fx.blendMode')}</span>
    <div class="f-wide">
      <Dropdown {value} label={t('editor.fx.blendMode')} options={blendOptions} onChange={(v) => set(v as Blend)} />
      {#if color !== null && setColor}<ColorButton value={color} label={t('editor.fx.color')} showLabel={false} onChange={setColor} />{/if}
    </div>
  </div>
{/snippet}

{#snippet angleRow(text: string, value: number, set: (v: number) => void, global: boolean | null = null, setGlobal: ((v: boolean) => void) | null = null)}
  <div class="f-row">
    <span class="f-label">{text}</span>
    <div class="f-wide">
      <AngleDial value={toDial(value)} label={text} onChange={(d) => set(fromDial(d))} />
      <input class="field f-num" type="number" min="-180" max="180" value={Math.round(value)} onchange={(e) => set(Math.max(-180, Math.min(180, Number(e.currentTarget.value) || 0)))} />
      <span class="muted">°</span>
      {#if global !== null && setGlobal}{@render chk(t('editor.fx.useGlobal'), global, setGlobal)}{/if}
    </div>
  </div>
{/snippet}

{#snippet contourRow(text: string, key: string, c: Contour, set: (c: Contour) => void, aa: boolean, setAa: (v: boolean) => void)}
  <div class="f-row">
    <span class="f-label">{text}</span>
    <div class="f-wide picker-host" data-open={contourOpen === key ? '' : undefined}>
      <button class="btn contour-key" title={c.name} aria-label={text} onclick={() => (contourOpen = contourOpen === key ? null : key)}>
        <svg viewBox="0 0 32 32" width="30" height="30" aria-hidden="true"><path d={contourPath(c)} /></svg>
      </button>
      {@render chk(t('editor.fx.antiAlias'), aa, setAa)}
      {#if contourOpen === key}
        <div class="pop well" role="listbox" aria-label={text}>
          {#each CONTOURS as preset (preset.name)}
            <button class="pop-item" role="option" aria-selected={preset.name === c.name} title={preset.name} onclick={() => { set(structuredClone(preset)); contourOpen = null }}>
              <svg viewBox="0 0 32 32" width="30" height="30" aria-hidden="true"><path d={contourPath(preset)} /></svg>
            </button>
          {/each}
        </div>
      {/if}
    </div>
  </div>
{/snippet}

{#snippet patternRow(text: string, key: string, id: string, set: (id: string) => void)}
  <div class="f-row">
    <span class="f-label">{text}</span>
    <div class="f-wide picker-host" data-open={picking === key ? '' : undefined}>
      <button class="btn pattern-key" title={id.startsWith('file:') ? id.slice(5) : patterns.find((p) => p.id === id)?.name ?? ''} aria-label={text} onclick={() => (picking = picking === key ? null : key)}>
        <span class="pattern-swatch" style:background-image={swatch(id) ? `url(${swatch(id)})` : 'none'}></span>
      </button>
      {#if picking === key}
        <div class="pop well" role="listbox" aria-label={text}>
          {#each patterns as p (p.id)}
            <button class="pop-item" role="option" aria-selected={p.id === id} title={p.name} onclick={() => { set(p.id); picking = null }}>
              <span class="pattern-swatch" style:background-image={swatch(p.id) ? `url(${swatch(p.id)})` : 'none'}></span>
            </button>
          {/each}
          <button class="btn small pop-load" onclick={() => void pickPatternFile(set)}>{t('editor.fx.loadPattern')}</button>
        </div>
      {/if}
    </div>
  </div>
{/snippet}

{#snippet gradientRow(uid: number, g: GradientFill, set: (patch: Partial<GradientFill>) => void, withLayout: boolean)}
  <div class="f-row">
    <span class="f-label">{t('editor.fx.gradient')}</span>
    <div class="f-wide">
      <button class="btn gradient-key" style:background={gradientCss(g.gradient)} aria-label={t('editor.fx.gradient')} aria-pressed={gradientOpen === uid} onclick={() => (gradientOpen = gradientOpen === uid ? null : uid)}></button>
      {@render chk(t('editor.fx.reverse'), g.reverse, (v) => set({ reverse: v }))}
    </div>
  </div>
  {#if gradientOpen === uid}
    <div class="gradient-edit">
      <GradientEditor value={{ gradient: g.gradient, style: 'linear', params: { angle: 0, scale: 100, reverse: false } }} mode="map" onChange={(next) => set({ gradient: $state.snapshot(next.gradient) as Gradient })} />
    </div>
  {/if}
  <div class="f-row">
    <span class="f-label">{t('editor.fx.style')}</span>
    <div class="f-wide">
      <Dropdown value={g.style} label={t('editor.fx.style')} options={(['linear', 'radial', 'angle', 'reflected', 'diamond'] as const).map((s) => ({ value: s, label: t(`editor.gradient.style.${s}`) }))} onChange={(v) => set({ style: v })} />
      {@render chk(t('editor.fx.align'), g.align, (v) => set({ align: v }))}
    </div>
  </div>
  {#if withLayout}
    {@render angleRow(t('editor.fx.angle'), g.angle, (v) => set({ angle: v }))}
  {/if}
  {@render num(t('editor.fx.scale'), g.scale, 10, 150, (v) => set({ scale: v }), '%')}
{/snippet}

{#snippet paintFields(e: Extract<Effect, { kind: 'stroke' | 'outerGlow' | 'innerGlow' }>)}
  <div class="f-row">
    <span class="f-label">{t('editor.fx.fillType')}</span>
    <div class="f-wide">
      <Dropdown value={e.fill} label={t('editor.fx.fillType')} options={(['color', 'gradient', 'pattern'] as const).map((v) => ({ value: v, label: t(`editor.fx.fill.${v}`) }))} onChange={(v) => edit(e.uid, { fill: v })} />
      {#if e.fill === 'color'}<ColorButton value={e.color} label={t('editor.fx.color')} showLabel={false} onChange={(c) => edit(e.uid, { color: c })} />{/if}
    </div>
  </div>
  {#if e.fill === 'gradient'}
    {@render gradientRow(e.uid, e.gradient, (patch) => edit(e.uid, { gradient: { ...e.gradient, ...patch } }), e.kind === 'stroke')}
  {:else if e.fill === 'pattern'}
    {@render patternRow(t('editor.fx.pattern'), `p${e.uid}`, e.pattern, (id) => edit(e.uid, { pattern: id }))}
    {@render num(t('editor.fx.scale'), e.patternScale, 1, 1000, (v) => edit(e.uid, { patternScale: v }), '%')}
  {/if}
{/snippet}

<!-- An open contour or pattern picker closes on a press outside it or on Esc, as the colour
     picker does (author, 3.3.0); Esc then leaves the dialog open. -->
<svelte:window
  onpointerdown={(e) => {
    if ((contourOpen !== null || picking !== null) && !(e.target as Element | null)?.closest?.('.picker-host[data-open]')) {
      contourOpen = null
      picking = null
    }
  }}
  onkeydowncapture={(e) => {
    if (e.key === 'Escape' && (contourOpen !== null || picking !== null)) {
      e.preventDefault()
      e.stopPropagation()
      contourOpen = null
      picking = null
    }
    // Delete in the list (a row's name has the focus after a click): the chosen effect goes.
    const target = e.target as Element | null
    if ((e.key === 'Delete' || e.key === 'Backspace') && selected && target?.closest?.('.fx-list') && !target.closest('input')) {
      e.preventDefault()
      remove()
    }
  }}
/>

<div class="layer-style">
  <nav class="fx-list well" class:sorting={drag !== null} aria-label={t('editor.fx.title')}>
    <button class="fx-item head" aria-current={page === 'styles'} onclick={() => onPage('styles')}>{t('editor.fx.styles')}</button>
    <button class="fx-item head" aria-current={page === 'blending'} onclick={() => onPage('blending')}>{t('editor.fx.blending')}</button>
    {#each listRows as row, i (`${row.kind}:${row.sub ?? ''}:${row.effect?.uid ?? 'none'}:${i}`)}
      {@const on = row.sub ? !!row.effect && (row.sub === 'contour' ? (row.effect as Extract<Effect, { kind: 'bevelEmboss' }>).contourOn : (row.effect as Extract<Effect, { kind: 'bevelEmboss' }>).textureOn) : !!row.effect?.enabled}
      {@const current = row.effect ? (row.sub ? page === `${row.sub}:${row.effect.uid}` : page === `fx:${row.effect.uid}`) : false}
      {@const mine = !row.sub && !!row.effect}
      <div
        class="fx-item"
        class:sub={!!row.sub}
        class:dragging={mine && drag?.uid === row.effect?.uid}
        class:drop-before={mine && drag?.over === row.effect?.uid && !drag?.after}
        class:drop-after={mine && drag?.over === row.effect?.uid && drag?.after}
        aria-current={current}
        data-fx={mine ? row.effect?.uid : undefined}
        role="presentation"
        onpointerdown={(e) => pressRow(e, row)}
      >
        <input type="checkbox" checked={on} aria-label={label(row)} onchange={(e) => toggle(row, e.currentTarget.checked)} />
        <button class="fx-name" onclick={() => choose(row)}>{label(row)}</button>
        {#if MULTI_KINDS.has(row.kind) && !row.sub}
          <button class="fx-plus" title={t('editor.fx.addTip')} aria-label={t('editor.fx.addTip')} onclick={() => onPage(`fx:${add(row.kind, row.effect).uid}`)}><Icon d="M12 5v14M5 12h14" size={14} /></button>
        {/if}
      </div>
    {/each}
  </nav>

  <section class="fx-page">
    {#if page === 'styles'}
      <h4 class="stamp">{t('editor.fx.styles')}</h4>
      <div class="style-grid">
        <button class="btn style-btn" onclick={() => onStyle({ ...emptyStyle(), fillOpacity: style.fillOpacity, blendIf: style.blendIf, channels: style.channels })}>
          {#if thumbs.none}<img src={thumbs.none} alt="" width="40" height="40" />{/if}
          <span>{t('editor.fx.preset.none')}</span>
        </button>
        {#each BUILT_IN as p (p.name)}
          <button class="btn style-btn" onclick={() => apply(p.style())}>
            {#if thumbs[`b:${p.name}`]}<img src={thumbs[`b:${p.name}`]} alt="" width="40" height="40" />{/if}
            <span>{t(`editor.fx.preset.${p.name}`)}</span>
          </button>
        {/each}
      </div>
      {#if saved.length > 0}
        <h4 class="stamp">{t('editor.fx.saved')}</h4>
        <div class="style-grid">
          {#each saved as s (s.name)}
            <span class="saved">
              <button class="btn style-btn" onclick={() => apply(s.style)}>
                {#if thumbs[`s:${s.name}`]}<img src={thumbs[`s:${s.name}`]} alt="" width="40" height="40" />{/if}
                <span>{s.name}</span>
              </button>
              <button class="led-key" title={t('editor.fx.forget')} aria-label={t('editor.fx.forget')} onclick={() => forget(s.name)}><Icon d="M6 6l12 12M18 6L6 18" size={12} /></button>
            </span>
          {/each}
        </div>
      {/if}
    {:else if page === 'blending'}
      <h4 class="stamp">{t('editor.fx.general')}</h4>
      {@render blendRow(blend, onBlend)}
      {@render num(t('editor.fx.opacity'), Math.round(opacity * 100), 0, 100, (v) => onOpacity(v / 100), '%')}
      <h4 class="stamp">{t('editor.fx.advanced')}</h4>
      {@render num(t('editor.fx.fillOpacity'), style.fillOpacity, 0, 100, (v) => onStyle({ ...style, fillOpacity: v }), '%')}
      <div class="f-row">
        <span class="f-label">{t('editor.fx.channels')}</span>
        <div class="f-wide">
          {#each ['R', 'G', 'B'] as ch, c (ch)}
            {@render chk(ch, style.channels[c]!, (v) => { const next = [...style.channels] as [boolean, boolean, boolean]; next[c] = v; onStyle({ ...style, channels: next }) })}
          {/each}
        </div>
      </div>
      {@render chk(t('editor.fx.blendInterior'), style.blendInterior, (v) => onStyle({ ...style, blendInterior: v }))}
      {@render chk(t('editor.fx.transparencyShapes'), style.transparencyShapes, (v) => onStyle({ ...style, transparencyShapes: v }))}
      <h4 class="stamp">{t('editor.fx.blendIf')}</h4>
      <div class="f-row">
        <span class="f-label">{t('editor.fx.channel')}</span>
        <div class="f-wide">
          <Dropdown value={String(blendIfChannel)} label={t('editor.fx.channel')} options={['0', '1', '2', '3'].map((v) => ({ value: v, label: t(`editor.fx.ch.${v}`) }))} onChange={(v) => (blendIfChannel = Number(v))} />
        </div>
      </div>
      {#each [0, 1] as const as side (side)}
        {@const r = rangeOf(side)}
        <div class="bif">
          <div class="bif-head"><span>{t(side === 0 ? 'editor.fx.thisLayer' : 'editor.fx.underlying')}</span><span class="muted">{r[0] === r[1] ? r[0] : `${r[0]}/${r[1]}`} &nbsp; {r[2] === r[3] ? r[2] : `${r[2]}/${r[3]}`}</span></div>
          <div class="bif-track" style:background={CHANNEL_TRACK[blendIfChannel]}>
            {#if r[0] === r[1]}
              <button class="bif-knob black" style:left={`${(r[0] / 255) * 100}%`} aria-label={t('editor.fx.blackPoint')} onpointerdown={(e) => dragRange(e, side, 'black', null)}></button>
            {:else}
              <button class="bif-knob black half" style:left={`${(r[0] / 255) * 100}%`} aria-label={t('editor.fx.blackPoint')} onpointerdown={(e) => dragRange(e, side, 'black', 0)}></button>
              <button class="bif-knob black half" style:left={`${(r[1] / 255) * 100}%`} aria-label={t('editor.fx.blackPoint')} onpointerdown={(e) => dragRange(e, side, 'black', 1)}></button>
            {/if}
            {#if r[2] === r[3]}
              <button class="bif-knob white" style:left={`${(r[2] / 255) * 100}%`} aria-label={t('editor.fx.whitePoint')} onpointerdown={(e) => dragRange(e, side, 'white', null)}></button>
            {:else}
              <button class="bif-knob white half" style:left={`${(r[2] / 255) * 100}%`} aria-label={t('editor.fx.whitePoint')} onpointerdown={(e) => dragRange(e, side, 'white', 0)}></button>
              <button class="bif-knob white half" style:left={`${(r[3] / 255) * 100}%`} aria-label={t('editor.fx.whitePoint')} onpointerdown={(e) => dragRange(e, side, 'white', 1)}></button>
            {/if}
          </div>
        </div>
      {/each}
      <p class="muted small">{t('editor.fx.splitTip')}</p>
    {:else if selected}
      {@const e = selected}
      {#if page.startsWith('contour:') && e.kind === 'bevelEmboss'}
        <h4 class="stamp">{t('editor.fx.contour')}</h4>
        {@render contourRow(t('editor.fx.contourShape'), `bc${e.uid}`, e.contour, (c) => edit(e.uid, { contour: c, contourOn: true }), e.contourAntiAlias, (v) => edit(e.uid, { contourAntiAlias: v }))}
        {@render num(t('editor.fx.range'), e.contourRange, 1, 100, (v) => edit(e.uid, { contourRange: v }), '%')}
      {:else if page.startsWith('texture:') && e.kind === 'bevelEmboss'}
        <h4 class="stamp">{t('editor.fx.texture')}</h4>
        {@render patternRow(t('editor.fx.pattern'), `bt${e.uid}`, e.texture, (id) => edit(e.uid, { texture: id, textureOn: true }))}
        {@render num(t('editor.fx.scale'), e.textureScale, 1, 1000, (v) => edit(e.uid, { textureScale: v }), '%')}
        {@render num(t('editor.fx.depth'), e.textureDepth, -1000, 1000, (v) => edit(e.uid, { textureDepth: v }), '%')}
        {@render chk(t('editor.fx.invert'), e.textureInvert, (v) => edit(e.uid, { textureInvert: v }))}
        {@render chk(t('editor.fx.link'), e.textureLink, (v) => edit(e.uid, { textureLink: v }))}
      {:else}
        <h4 class="stamp">{t(`editor.fx.kind.${e.kind}`)}</h4>
        {#if e.kind === 'dropShadow' || e.kind === 'innerShadow'}
          {@render blendRow(e.blend, (v) => edit(e.uid, { blend: v }), e.color, (c) => edit(e.uid, { color: c }))}
          {@render num(t('editor.fx.opacity'), e.opacity, 0, 100, (v) => edit(e.uid, { opacity: v }), '%')}
          {@render angleRow(t('editor.fx.angle'), e.useGlobalLight ? light.angle : e.angle, (v) => (e.useGlobalLight ? onLight({ ...light, angle: v }) : edit(e.uid, { angle: v })), e.useGlobalLight, (v) => edit(e.uid, { useGlobalLight: v, angle: light.angle }))}
          <!-- 0..250 like Size: the slider used to run to 30 000, its middle read 20 000 px, and Rust draws nothing past 512 px (MAX_REACH) anyway. -->
          {@render num(t('editor.fx.distance'), e.distance, 0, 250, (v) => edit(e.uid, { distance: v }), 'px')}
          {@render num(t(e.kind === 'dropShadow' ? 'editor.fx.spread' : 'editor.fx.choke'), e.spread, 0, 100, (v) => edit(e.uid, { spread: v }), '%')}
          {@render num(t('editor.fx.size'), e.size, 0, 250, (v) => edit(e.uid, { size: v }), 'px')}
          <h4 class="stamp">{t('editor.fx.quality')}</h4>
          {@render contourRow(t('editor.fx.contourShape'), `c${e.uid}`, e.contour, (c) => edit(e.uid, { contour: c }), e.antiAlias, (v) => edit(e.uid, { antiAlias: v }))}
          {@render num(t('editor.fx.noise'), e.noise, 0, 100, (v) => edit(e.uid, { noise: v }), '%')}
          {#if e.kind === 'dropShadow'}{@render chk(t('editor.fx.knocksOut'), e.knocksOut, (v) => edit(e.uid, { knocksOut: v }))}{/if}
        {:else if e.kind === 'outerGlow' || e.kind === 'innerGlow'}
          {@render blendRow(e.blend, (v) => edit(e.uid, { blend: v }))}
          {@render num(t('editor.fx.opacity'), e.opacity, 0, 100, (v) => edit(e.uid, { opacity: v }), '%')}
          {@render num(t('editor.fx.noise'), e.noise, 0, 100, (v) => edit(e.uid, { noise: v }), '%')}
          {@render paintFields(e)}
          <h4 class="stamp">{t('editor.fx.elements')}</h4>
          <div class="f-row">
            <span class="f-label">{t('editor.fx.technique')}</span>
            <div class="f-wide"><Dropdown value={e.technique} label={t('editor.fx.technique')} options={[{ value: 'softer' as const, label: t('editor.fx.softer') }, { value: 'precise' as const, label: t('editor.fx.precise') }]} onChange={(v) => edit(e.uid, { technique: v })} /></div>
          </div>
          {#if e.kind === 'innerGlow'}
            <div class="f-row">
              <span class="f-label">{t('editor.fx.source')}</span>
              <div class="f-wide"><Dropdown value={e.source} label={t('editor.fx.source')} options={[{ value: 'center' as const, label: t('editor.fx.center') }, { value: 'edge' as const, label: t('editor.fx.edge') }]} onChange={(v) => edit(e.uid, { source: v })} /></div>
            </div>
          {/if}
          {@render num(t(e.kind === 'outerGlow' ? 'editor.fx.spread' : 'editor.fx.choke'), e.spread, 0, 100, (v) => edit(e.uid, { spread: v }), '%')}
          {@render num(t('editor.fx.size'), e.size, 0, 250, (v) => edit(e.uid, { size: v }), 'px')}
          <h4 class="stamp">{t('editor.fx.quality')}</h4>
          {@render contourRow(t('editor.fx.contourShape'), `c${e.uid}`, e.contour, (c) => edit(e.uid, { contour: c }), e.antiAlias, (v) => edit(e.uid, { antiAlias: v }))}
          {@render num(t('editor.fx.range'), e.range, 1, 100, (v) => edit(e.uid, { range: v }), '%')}
          {@render num(t('editor.fx.jitter'), e.jitter, 0, 100, (v) => edit(e.uid, { jitter: v }), '%')}
        {:else if e.kind === 'stroke'}
          {@render num(t('editor.fx.size'), e.size, 1, 250, (v) => edit(e.uid, { size: v }), 'px')}
          <div class="f-row">
            <span class="f-label">{t('editor.fx.position')}</span>
            <div class="f-wide"><Dropdown value={e.position} label={t('editor.fx.position')} options={(['outside', 'inside', 'center'] as const).map((v) => ({ value: v, label: t(`editor.fx.pos.${v}`) }))} onChange={(v) => edit(e.uid, { position: v })} /></div>
          </div>
          {@render blendRow(e.blend, (v) => edit(e.uid, { blend: v }))}
          {@render num(t('editor.fx.opacity'), e.opacity, 0, 100, (v) => edit(e.uid, { opacity: v }), '%')}
          {@render chk(t('editor.fx.overprint'), e.overprint, (v) => edit(e.uid, { overprint: v }))}
          {@render paintFields(e)}
        {:else if e.kind === 'satin'}
          {@render blendRow(e.blend, (v) => edit(e.uid, { blend: v }), e.color, (c) => edit(e.uid, { color: c }))}
          {@render num(t('editor.fx.opacity'), e.opacity, 0, 100, (v) => edit(e.uid, { opacity: v }), '%')}
          {@render angleRow(t('editor.fx.angle'), e.angle, (v) => edit(e.uid, { angle: v }))}
          {@render num(t('editor.fx.distance'), e.distance, 1, 250, (v) => edit(e.uid, { distance: v }), 'px')}
          {@render num(t('editor.fx.size'), e.size, 0, 250, (v) => edit(e.uid, { size: v }), 'px')}
          {@render contourRow(t('editor.fx.contourShape'), `c${e.uid}`, e.contour, (c) => edit(e.uid, { contour: c }), e.antiAlias, (v) => edit(e.uid, { antiAlias: v }))}
          {@render chk(t('editor.fx.invert'), e.invert, (v) => edit(e.uid, { invert: v }))}
        {:else if e.kind === 'colorOverlay'}
          {@render blendRow(e.blend, (v) => edit(e.uid, { blend: v }), e.color, (c) => edit(e.uid, { color: c }))}
          {@render num(t('editor.fx.opacity'), e.opacity, 0, 100, (v) => edit(e.uid, { opacity: v }), '%')}
        {:else if e.kind === 'gradientOverlay'}
          {@render blendRow(e.blend, (v) => edit(e.uid, { blend: v }))}
          {@render num(t('editor.fx.opacity'), e.opacity, 0, 100, (v) => edit(e.uid, { opacity: v }), '%')}
          {@render gradientRow(e.uid, e, (patch) => edit(e.uid, patch), true)}
        {:else if e.kind === 'patternOverlay'}
          {@render blendRow(e.blend, (v) => edit(e.uid, { blend: v }))}
          {@render num(t('editor.fx.opacity'), e.opacity, 0, 100, (v) => edit(e.uid, { opacity: v }), '%')}
          {@render patternRow(t('editor.fx.pattern'), `p${e.uid}`, e.pattern, (id) => edit(e.uid, { pattern: id }))}
          {@render angleRow(t('editor.fx.angle'), e.angle, (v) => edit(e.uid, { angle: v }))}
          {@render num(t('editor.fx.scale'), e.scale, 1, 1000, (v) => edit(e.uid, { scale: v }), '%')}
          {@render chk(t('editor.fx.link'), e.link, (v) => edit(e.uid, { link: v }))}
        {:else if e.kind === 'bevelEmboss'}
          <div class="f-row">
            <span class="f-label">{t('editor.fx.style')}</span>
            <div class="f-wide"><Dropdown value={e.style} label={t('editor.fx.style')} options={(['outer', 'inner', 'emboss', 'pillow', 'stroke'] as const).map((v) => ({ value: v, label: t(`editor.fx.bevel.${v}`) }))} onChange={(v) => edit(e.uid, { style: v })} /></div>
          </div>
          <div class="f-row">
            <span class="f-label">{t('editor.fx.technique')}</span>
            <div class="f-wide"><Dropdown value={e.technique} label={t('editor.fx.technique')} options={(['smooth', 'chiselHard', 'chiselSoft'] as const).map((v) => ({ value: v, label: t(`editor.fx.tech.${v}`) }))} onChange={(v) => edit(e.uid, { technique: v })} /></div>
          </div>
          {@render num(t('editor.fx.depth'), e.depth, 1, 1000, (v) => edit(e.uid, { depth: v }), '%')}
          <div class="f-row">
            <span class="f-label">{t('editor.fx.direction')}</span>
            <div class="f-wide"><Dropdown value={e.direction} label={t('editor.fx.direction')} options={[{ value: 'up' as const, label: t('editor.fx.up') }, { value: 'down' as const, label: t('editor.fx.down') }]} onChange={(v) => edit(e.uid, { direction: v })} /></div>
          </div>
          {@render num(t('editor.fx.size'), e.size, 0, 250, (v) => edit(e.uid, { size: v }), 'px')}
          {@render num(t('editor.fx.soften'), e.soften, 0, 16, (v) => edit(e.uid, { soften: v }), 'px')}
          <h4 class="stamp">{t('editor.fx.shading')}</h4>
          {@render angleRow(t('editor.fx.angle'), e.useGlobalLight ? light.angle : e.angle, (v) => (e.useGlobalLight ? onLight({ ...light, angle: v }) : edit(e.uid, { angle: v })), e.useGlobalLight, (v) => edit(e.uid, { useGlobalLight: v, angle: light.angle, altitude: light.altitude }))}
          {@render num(t('editor.fx.altitude'), e.useGlobalLight ? light.altitude : e.altitude, 0, 90, (v) => (e.useGlobalLight ? onLight({ ...light, altitude: v }) : edit(e.uid, { altitude: v })), '°')}
          {@render contourRow(t('editor.fx.glossContour'), `g${e.uid}`, e.glossContour, (c) => edit(e.uid, { glossContour: c }), e.glossAntiAlias, (v) => edit(e.uid, { glossAntiAlias: v }))}
          <div class="f-row">
            <span class="f-label">{t('editor.fx.highlight')}</span>
            <div class="f-wide">
              <Dropdown value={e.highlightBlend} label={t('editor.fx.highlight')} options={blendOptions} onChange={(v) => edit(e.uid, { highlightBlend: v as Blend })} />
              <ColorButton value={e.highlightColor} label={t('editor.fx.highlight')} showLabel={false} onChange={(c) => edit(e.uid, { highlightColor: c })} />
            </div>
          </div>
          {@render num(t('editor.fx.opacity'), e.highlightOpacity, 0, 100, (v) => edit(e.uid, { highlightOpacity: v }), '%')}
          <div class="f-row">
            <span class="f-label">{t('editor.fx.shadowMode')}</span>
            <div class="f-wide">
              <Dropdown value={e.shadowBlend} label={t('editor.fx.shadowMode')} options={blendOptions} onChange={(v) => edit(e.uid, { shadowBlend: v as Blend })} />
              <ColorButton value={e.shadowColor} label={t('editor.fx.shadowMode')} showLabel={false} onChange={(c) => edit(e.uid, { shadowColor: c })} />
            </div>
          </div>
          {@render num(t('editor.fx.opacity'), e.shadowOpacity, 0, 100, (v) => edit(e.uid, { shadowOpacity: v }), '%')}
        {/if}
      {/if}
    {/if}
  </section>

  <aside class="fx-side">
    <button class="btn primary" onclick={onOk}>{t('action.ok')}</button>
    <button class="btn" onclick={onCancel}>{t('action.cancel')}</button>
    {#if naming === null}
      <button class="btn" onclick={() => (naming = '')}>{t('editor.fx.newStyle')}</button>
    {:else}
      <!-- svelte-ignore a11y_autofocus -->
      <input class="field" placeholder={t('editor.fx.styleName')} autofocus bind:value={naming} onkeydown={(e) => { if (e.key === 'Enter') saveNew(); else if (e.key === 'Escape') { e.stopPropagation(); naming = null } }} />
      <button class="btn small" onclick={saveNew}>{t('editor.fx.save')}</button>
    {/if}
    <!-- With the other buttons, as the author asked (3.3.0); it resets the effect on the page. -->
    <button class="btn" disabled={!selected || !page.startsWith('fx:')} onclick={() => selected && resetPage(selected)}>{t('editor.fx.reset')}</button>
    {@render chk(t('editor.fx.preview'), preview, onPreview)}
    <div class="swatch well" aria-label={t('editor.fx.swatch')}>
      {#if current}<img src={current} alt="" width={SAMPLE} height={SAMPLE} />{/if}
    </div>
  </aside>
</div>

<style>
  /* Above the dialog's rust sheet (.foundry-dialog::before, z-index 0), as the dialog's own
     children are: that rule in EditorTool is scoped and does not reach a child component, so
     the rust lay over the list and the buttons (author, 3.3.0). */
  .layer-style {
    position: relative;
    z-index: 1;
    display: grid;
    grid-template-columns: 210px minmax(420px, 1fr) 130px;
    gap: 12px;
    min-height: 460px;
    max-height: min(640px, calc(100vh - 220px));
  }

  .fx-list {
    display: flex;
    flex-direction: column;
    overflow-y: auto;
    padding: 4px;
    user-select: none;
  }

  /* A row dragged into order (pressRow): it dims, a hazard line marks where it lands. */
  .fx-list.sorting,
  .fx-list.sorting * {
    cursor: grabbing;
  }

  .fx-item.dragging {
    opacity: 0.55;
  }

  .fx-item.drop-before {
    box-shadow: inset 0 2px 0 var(--hazard);
  }

  .fx-item.drop-after {
    box-shadow: inset 0 -2px 0 var(--hazard);
  }

  .fx-item {
    display: flex;
    align-items: center;
    gap: 6px;
    min-height: 26px;
    padding: 0 6px;
    border: 0;
    background: none;
    color: var(--text-1);
    font: inherit;
    text-align: left;
  }

  .fx-item.head {
    cursor: pointer;
    font-weight: 700;
  }

  .fx-item.sub {
    padding-left: 24px;
  }

  .fx-item[aria-current='true'] {
    background: color-mix(in srgb, var(--hazard) 22%, transparent);
  }

  .fx-name {
    flex: 1;
    padding: 0;
    border: 0;
    background: none;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .fx-plus {
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    padding: 0;
    border: 1px solid var(--steel-0);
    background: var(--steel-2);
    color: var(--text-bright);
    cursor: pointer;
  }

  .fx-page {
    display: flex;
    flex-direction: column;
    gap: 8px;
    overflow-y: auto;
    padding-right: 4px;
  }

  .fx-page h4 {
    margin: 6px 0 0;
  }

  .f-row {
    display: grid;
    grid-template-columns: 120px 1fr 64px 24px;
    align-items: center;
    gap: 8px;
  }

  .f-row:has(.f-wide) {
    grid-template-columns: 120px 1fr;
  }

  .f-row input[type='range'] {
    width: 100%;
  }

  .f-num {
    width: 64px;
  }

  .f-wide {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .f-check {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .picker-host {
    position: relative;
  }

  .contour-key,
  .pattern-key {
    width: 40px;
    height: 36px;
    padding: 2px;
  }

  .contour-key svg path,
  .pop-item svg path {
    fill: none;
    stroke: currentColor;
    stroke-width: 1.6;
  }

  .pattern-swatch {
    display: block;
    width: 30px;
    height: 30px;
    background-repeat: repeat;
    background-size: auto;
    image-rendering: pixelated;
    border: 1px solid var(--steel-0);
  }

  .gradient-key {
    width: 180px;
    height: 24px;
    padding: 0;
    border: 1px solid var(--steel-0);
  }

  .gradient-edit {
    padding: 8px;
    border: 1px solid var(--steel-0);
  }

  .pop {
    position: absolute;
    top: calc(100% + 4px);
    left: 0;
    z-index: 5;
    display: grid;
    grid-template-columns: repeat(6, 38px);
    gap: 4px;
    padding: 6px;
    box-shadow: var(--shadow-3);
  }

  .pop-item {
    display: grid;
    place-items: center;
    width: 38px;
    height: 38px;
    padding: 0;
    border: 1px solid var(--steel-0);
    background: var(--well-1);
    color: var(--text-1);
    cursor: pointer;
  }

  .pop-item[aria-selected='true'] {
    outline: 2px solid var(--hazard);
  }

  .pop-load {
    grid-column: 1 / -1;
  }

  .style-grid {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 6px;
  }

  .saved {
    display: flex;
    gap: 4px;
  }

  .saved .btn {
    flex: 1;
  }

  .bif {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .bif-head {
    display: flex;
    justify-content: space-between;
  }

  .bif-track {
    position: relative;
    height: 14px;
    margin: 0 8px 10px;
    border: 1px solid var(--steel-0);
  }

  .bif-knob {
    position: absolute;
    top: 100%;
    width: 0;
    height: 0;
    padding: 0;
    border-right: 7px solid transparent;
    border-bottom: 10px solid var(--steel-0);
    border-left: 7px solid transparent;
    background: none;
    transform: translateX(-50%);
    cursor: ew-resize;
  }

  .bif-knob.white {
    border-bottom-color: var(--text-bright);
    filter: drop-shadow(0 0 1px var(--steel-0));
  }

  .bif-knob.half {
    border-right-width: 4px;
    border-left-width: 4px;
  }

  .style-btn {
    flex-direction: column;
    gap: 4px;
    height: auto;
    padding: 6px;
  }

  .style-btn img,
  .swatch img {
    display: block;
    image-rendering: auto;
  }

  .swatch {
    display: grid;
    place-items: center;
    width: 72px;
    height: 72px;
    align-self: center;
  }

  .fx-side {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .small {
    font-size: var(--fs-sm);
  }
</style>

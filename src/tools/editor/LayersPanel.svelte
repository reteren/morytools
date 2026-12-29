<!--
  The Layers panel: top layer first, as in Photoshop. Eye, thumbnail, name
  (double-click to rename); opacity and blend mode of the active layer
  above the list; stack actions in the row context menu. Every
  change is one undo step (core/ops.ts).
-->
<script lang="ts">
  import { confirm } from '../../lib/stores/confirm.svelte'
  import Dropdown from '../../lib/components/Dropdown.svelte'
  import Icon from '../../lib/components/Icon.svelte'
  import { floating } from '../../lib/floating'
  import type { History } from '../../lib/history'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { toast, toastSaved } from '../../lib/stores/app.svelte'
  import { BLEND_GROUPS, ctx2d, Layer, type Blend, type EditorDoc } from './core/doc.svelte'
  import * as ops from './core/ops'
  import { layerPicture } from './core/layerio.svelte'
  import { CAMERA_RAW } from './core/cameraraw'
  import { FILTERS, type FilterDef } from './core/filters'
  import { GLITCHERY } from './core/glitchgpu'
  import type { PanelEffect } from './core/paneleffect'
  import { EFFECT_KINDS, type LayerStyle } from './core/layerstyle'

  let {
    doc,
    history,
    onChange,
    beforeChange = () => {},
    onCreateFilter = () => {},
    onCreatePanelEffect = () => {},
    onCreateFill = () => {},
    onEditLayer = () => {},
    onCreateGradient = () => {},
    onMerge = undefined,
    onConvertSmart = () => {},
    onRasterize = () => {},
    onLayerStyle = () => {},
    onSetStyle = () => {},
    onCopyStyle = () => {},
    onPasteStyle = () => {},
    onClearStyle = () => {},
  }: {
    doc: EditorDoc
    history: History
    onChange: () => void
    /** Places what is still in progress on the canvas (a free transform) before the stack changes. */
    beforeChange?: () => void
    onCreateFilter?: (kind: 'modifier' | 'effect', def: FilterDef) => void
    onCreatePanelEffect?: (fx: PanelEffect) => void
    onCreateFill?: () => void
    onEditLayer?: (layer: Layer) => void
    onCreateGradient?: (kind: 'gradient' | 'gradientMap') => void
    onMerge?: () => void
    /** Layer › Convert to Smart Object, on the picked layers. */
    onConvertSmart?: () => void
    /** Layer › Rasterize, on the active smart object. */
    onRasterize?: () => void
    /** The Layer Style dialog for `layer`, at `page` (an effect's row opens its page). */
    onLayerStyle?: (layer: Layer, page?: string) => void
    /** One undoable change of a layer's style (the fx eyes). */
    onSetStyle?: (layer: Layer, style: LayerStyle | null, label: string) => void
    onCopyStyle?: () => void
    onPasteStyle?: () => void
    onClearStyle?: () => void
  } = $props()

  const THUMB = 36
  let renaming = $state<number | null>(null)
  let anchorId = $state<number | null>(null)
  let press: { id: number; y: number; pointerId: number } | null = null
  let dragging = $state<number | null>(null)
  /** Where a dragged layer lands: above or below a row, or into a group (top of it). */
  let drop = $state<{ id: number; pos: 'above' | 'below' | 'into'; end?: boolean } | null>(null)
  let menu = $state<{ x: number; y: number } | null>(null)
  let menuNode = $state<HTMLDivElement>()
  let preview: { layer: Layer; original: Blend; dirty: boolean } | null = null
  let expanded = $state<Set<number>>(new Set())
  function gradientThumb(value: unknown): string { return value ? 'linear-gradient(90deg,#111,#eee)' : 'var(--well-0)' }
  let createMenu = $state<'modifier' | 'effect' | 'content' | null>(null)
  /** Layers whose effects are listed under them (the fx key, as Photoshop's triangle). */
  let fxOpen = $state<number[]>([])
  const styleable = (l: Layer): boolean => l.kind === 'raster' || l.kind === 'smart' || l.kind === 'text' || l.kind === 'fill' || l.kind === 'gradient'
  /** Live filters have no place or opacity of their own until baked (author, 2026-11-05). */
  const live = (layer: Layer | undefined) => !!layer && (layer.kind === 'modifier' || layer.kind === 'effect' || layer.kind === 'gradientMap') && !layer.baked
  /** Motion blur is a one-off from the Filter menu only (author, 2026-11-05). */
  const EFFECT_LAYER_FILTERS = FILTERS.filter((f) => f.group !== 'adjust' && f.kind !== 'motionBlur' && f.layer !== false)

  const active = $derived(doc.layer)
  /** Top first. */
  type PanelRow = { layer: Layer; index: number; depth: number; parent: Layer | null }
  const rows = $derived.by(() => {
    const out: PanelRow[] = []
    const visit = (layer: Layer, index: number, depth: number, parent: Layer | null): void => {
      out.push({ layer, index, depth, parent })
      if (layer.kind === 'group' && expanded.has(layer.id)) {
        for (let i = layer.children.length - 1; i >= 0; i--) visit(layer.children[i]!, index, depth + 1, layer)
      }
    }
    for (let i = doc.layers.length - 1; i >= 0; i--) visit(doc.layers[i]!, i, 0, null)
    return out
  })

  /** Side of the small copy a thumbnail measures the layer's content on. */
  const PROBE = 160

  /**
   * Box of the non-transparent pixels of a layer, layer coordinates, found on a
   * small copy so it stays cheap on big layers; null when the layer is empty.
   */
  function contentBox(l: Layer): { x: number; y: number; width: number; height: number } | null {
    const s = Math.min(1, PROBE / Math.max(l.width, l.height))
    const pw = Math.max(1, Math.ceil(l.width * s))
    const ph = Math.max(1, Math.ceil(l.height * s))
    const probe = document.createElement('canvas')
    probe.width = pw
    probe.height = ph
    const g = probe.getContext('2d', { willReadFrequently: true })!
    g.drawImage(l.canvas, 0, 0, pw, ph)
    const d = g.getImageData(0, 0, pw, ph).data
    let x0 = pw
    let y0 = ph
    let x1 = -1
    let y1 = -1
    for (let y = 0; y < ph; y++) {
      for (let x = 0; x < pw; x++) {
        if (d[(y * pw + x) * 4 + 3] === 0) continue
        if (x < x0) x0 = x
        if (x > x1) x1 = x
        if (y < y0) y0 = y
        y1 = y
      }
    }
    if (x1 < 0) return null
    const bx = Math.max(0, Math.floor(x0 / s))
    const by = Math.max(0, Math.floor(y0 / s))
    return { x: bx, y: by, width: Math.min(l.width, Math.ceil((x1 + 1) / s)) - bx, height: Math.min(l.height, Math.ceil((y1 + 1) / s)) - by }
  }

  /**
   * The layer's own content, cropped to its pixels and scaled to fill the square
   * (author, 2026-11-05: the whole document shrunk to 36 px showed nothing of
   * most layers). Drawn at the screen's pixel density. The other fields are there
   * so the action re-draws when the pixels, place or document size change.
   */
  function thumb(canvas: HTMLCanvasElement, arg: { layer: Layer; v: number; x: number; y: number; w: number; h: number }): { update: (a: typeof arg) => void } {
    const draw = ({ layer: l }: typeof arg) => {
      const px = Math.round(THUMB * (window.devicePixelRatio || 1))
      if (canvas.width !== px) canvas.width = px
      if (canvas.height !== px) canvas.height = px
      const g = ctx2d(canvas)
      g.clearRect(0, 0, px, px)
      const b = contentBox(l)
      if (!b) return
      const s = Math.min(px / b.width, px / b.height)
      const w = b.width * s
      const h = b.height * s
      g.imageSmoothingQuality = 'high'
      g.drawImage(l.canvas, b.x, b.y, b.width, b.height, (px - w) / 2, (px - h) / 2, w, h)
    }
    draw(arg)
    return { update: draw }
  }

  /** One undo step named `label` (the History panel shows it). */
  function act(label: string, fn: () => void): void {
    beforeChange()
    history.label = label
    fn()
    onChange()
  }

  function rename(layer: Layer, name: string): void {
    renaming = null
    const n = name.trim()
    if (n) act(t('editor.history.rename'), () => ops.setLayerProp(doc, history, layer, 'name', n))
  }

  function select(index: number, ctrl: boolean, shift: boolean, selectedLayer?: Layer): void {
    const layer = selectedLayer ?? doc.layers[index]
    if (!layer) return
    if (shift && anchorId !== null) {
      const anchor = doc.layers.findIndex((item) => item.id === anchorId)
      if (anchor >= 0) {
        doc.picked = doc.layers.slice(Math.min(index, anchor), Math.max(index, anchor) + 1).map((item) => item.id)
        doc.activeId = layer.id
        return
      }
    }
    if (ctrl) {
      const current = doc.picked.length > 0 ? doc.picked : (doc.layer ? [doc.layer.id] : [])
      if (current.includes(layer.id) && current.length > 1) {
        doc.picked = current.filter((id) => id !== layer.id)
        const remaining = doc.layers.findIndex((item) => item.id === doc.picked.at(-1))
        doc.activeId = remaining >= 0 ? doc.layers[remaining]!.id : layer.id
      } else {
        doc.picked = [...new Set([...current, layer.id])]
        doc.activeId = layer.id
      }
    } else {
      doc.activeId = layer.id
      doc.picked = [layer.id]
    }
    anchorId = layer.id
  }

  /** True when `id` is `root` or lies inside it. */
  function within(root: Layer, id: number): boolean {
    return root.id === id || (root.kind === 'group' && root.children.some((c) => within(c, id)))
  }

  function pointerMove(e: PointerEvent): void {
    if (!press || e.pointerId !== press.pointerId) return
    if (dragging === null && Math.abs(e.clientY - press.y) < 5) return
    dragging = press.id
    const moved = doc.find(dragging)
    const el = document.elementFromPoint(e.clientX, e.clientY)
    const hit = el?.closest<HTMLElement>('[data-layer-id]')
    if (!moved || !el?.closest('.list')) { drop = null; return }
    if (!hit) {
      // Under the last row: the very bottom of the stack.
      const bottom = doc.layers[0]
      drop = bottom && !within(moved, bottom.id) ? { id: bottom.id, pos: 'below', end: true } : null
      return
    }
    const row = rows.find(({ layer }) => layer.id === Number(hit.dataset.layerId))
    if (!row || within(moved, row.layer.id)) { drop = null; return }
    const b = hit.getBoundingClientRect()
    const f = (e.clientY - b.top) / b.height
    // A group row has three bands: above it, into it, below it.
    if (row.layer.kind === 'group') drop = { id: row.layer.id, pos: f < 0.3 ? 'above' : f > 0.7 && !expanded.has(row.layer.id) ? 'below' : 'into' }
    else drop = { id: row.layer.id, pos: f < 0.5 ? 'above' : 'below' }
  }

  function pointerUp(e: PointerEvent): void {
    if (!press || e.pointerId !== press.pointerId) return
    const moved = dragging !== null ? doc.find(dragging) : undefined
    const target = drop ? doc.find(drop.id) : undefined
    if (moved && target && drop) {
      // Lists are bottom first, the panel top first: "above" is index + 1.
      let parent: Layer | null
      let index: number
      if (drop.pos === 'into') {
        parent = target
        index = target.children.length
        if (!expanded.has(target.id)) expanded = new Set([...expanded, target.id])
      } else {
        parent = doc.parentOf(target)
        const siblings = parent?.children ?? doc.layers
        index = siblings.indexOf(target) + (drop.pos === 'above' ? 1 : 0)
      }
      const p = parent
      act(t('editor.history.order'), () => ops.moveLayerToParent(doc, history, moved, p, index))
    }
    press = null
    dragging = null
    drop = null
  }

  function pointerCancel(e: PointerEvent): void {
    if (!press || e.pointerId !== press.pointerId) return
    press = null
    dragging = null
    drop = null
  }

  function previewBlend(value: Blend | null): void {
    if (value === null) {
      if (preview) {
        preview.layer.blend = preview.original
        doc.rev++
        doc.dirty = preview.dirty
      }
      preview = null
      return
    }
    if (!preview || preview.layer !== active) {
      previewBlend(null)
      if (!active) return
      preview = { layer: active, original: active.blend, dirty: doc.dirty }
    }
    preview.layer.blend = value
    doc.rev++
  }

  function commitBlend(value: Blend): void {
    const layer = preview?.layer ?? active
    if (!layer) return
    previewBlend(null)
    act(t('editor.history.blend'), () => ops.setLayerProp(doc, history, layer, 'blend', value, false))
  }

  function openMenu(e: MouseEvent, index: number, selectedLayer?: Layer): void {
    e.preventDefault()
    const layer = selectedLayer ?? doc.layers[index]
    if (!layer) return
    if (!doc.picked.includes(layer.id)) select(index, false, false, layer)
    menu = { x: e.clientX, y: e.clientY }
  }

  function menuAction(label: string, action: () => void): void {
    menu = null
    act(label, action)
  }

  async function exportLayer(): Promise<void> {
    menu = null
    beforeChange()
    const layer = active
    if (!layer) return
    try {
      // The layer alone as it looks: its effects, mask and opacity drawn in.
      const canvas = await layerPicture(layer, doc, layer.opacity)
      const blob = await new Promise<Blob>((resolve, reject) => canvas.toBlob((value) => value ? resolve(value) : reject(new Error('toBlob failed')), 'image/png'))
      const staged = await ipc.editorPutPng(blob, layer.name)
      const args = { staged, source: null, tool: 'editor' as const, width: doc.width, height: doc.height, overwrite: false }
      let result = await ipc.saveResult(args)
      if (result.kind === 'exists') {
        const overwrite = await confirm(t('result.exists', { path: result.path }), { kind: 'warning', okLabel: t('action.overwrite') })
        if (!overwrite) return
        result = await ipc.saveResult({ ...args, overwrite: true })
      }
      toastSaved(result.path)
    } catch (error) {
      toast(errorText(ipc.asMoryError(error)))
    }
  }

  /** Ctrl+G: the picked layers go into a new group. */
  function groupPicked(): void {
    const selected = doc.pickedLayers()
    if (selected.length < 1) return
    act(t('editor.newGroup'), () => ops.groupPicked(doc, history, t('editor.newGroup')))
  }

  /** The button: an empty group right above the active layer (author, 2026-11-05). */
  function newGroup(): void {
    act(t('editor.newGroup'), () => ops.addLayer(doc, history, Layer.group(ops.uniqueName(doc, t('editor.group')))))
  }

  function createContent(kind: 'fill' | 'gradient' | 'gradientMap'): void {
    createMenu = null
    if (kind === 'fill') onCreateFill()
    else onCreateGradient(kind)
  }

  function chooseFilter(kind: 'modifier' | 'effect', def: FilterDef): void {
    createMenu = null
    onCreateFilter(kind, def)
  }

  function toggleGroup(layer: Layer): void {
    if (layer.kind !== 'group') return
    const next = new Set(expanded)
    if (next.has(layer.id)) next.delete(layer.id)
    else next.add(layer.id)
    expanded = next
  }
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key === 'Escape') { menu = null; createMenu = null; return }
    if (!(e.ctrlKey || e.metaKey) || e.key.toLowerCase() !== 'g') return
    e.preventDefault()
    if (e.shiftKey) act(t('editor.ungroup'), () => ops.ungroupPicked(doc, history))
    else groupPicked()
  }}
  onpointermove={pointerMove}
  onpointerup={pointerUp}
  onpointercancel={pointerCancel}
  onpointerdown={(e) => {
    if (menu && !menuNode?.contains(e.target as Node)) menu = null
    if (createMenu && !(e.target as Element).closest('.action-menu')) createMenu = null
  }}
/>

<section class="layers">
  <header class="head">
    <span class="label">{t('editor.layers')}</span>
  </header>

  {#if active}
    <div class="props">
      <Dropdown
        value={active.blend}
        label={t('editor.blend')}
        options={BLEND_GROUPS.flatMap((group) => group.map((b, i) => ({ value: b, label: t(`editor.blendMode.${b}`), divider: i === 0 })))}
        onChange={commitBlend}
        onPreview={previewBlend}
      />
      <label class="opacity" title={t('editor.opacity')}>
        <span class="label">{t('editor.opacityShort')}</span>
        <input
          type="range"
          min="0"
          max="100"
          disabled={live(active)}
          value={Math.round(active.opacity * 100)}
          oninput={(e) => act(t('editor.history.opacity'), () => ops.setLayerProp(doc, history, active, 'opacity', Number(e.currentTarget.value) / 100))}
        />
        <span class="pct">{Math.round(active.opacity * 100)}%</span>
      </label>
    </div>
  {/if}

  <ul class="list well" class:drop-end={dragging !== null && drop?.end} role="listbox" aria-label={t('editor.layers')}>
    {#each rows as row (row.layer.id)}
      {@const layer = row.layer}
      {@const index = row.index}
      <li
        class="row"
        style:padding-left={`${4 + row.depth * 14}px`}
        class:active={layer.id === doc.activeId}
        class:picked={doc.picked.includes(layer.id) || (doc.picked.length === 0 && layer.id === doc.activeId)}
        class:drop-top={dragging !== null && drop?.id === layer.id && drop.pos === 'above'}
        class:drop-bottom={dragging !== null && drop?.id === layer.id && drop.pos === 'below' && !drop.end}
        class:drop-group={dragging !== null && drop?.id === layer.id && drop.pos === 'into'}
        data-layer-id={layer.id}
        role="option"
        tabindex="0"
        aria-selected={doc.picked.includes(layer.id) || (doc.picked.length === 0 && layer.id === doc.activeId)}
        oncontextmenu={(e) => openMenu(e, index, layer)}
        ondblclick={(e) => {
          // As in Photoshop: the name renames, a fill's or filter's picture edits it, a smart
          // object's opens its contents, anywhere else opens Layer Style.
          const el = e.target as Element
          if (layer.baked || el.closest('.name, .name-edit, .eye, .disclosure, .smart-thumb, .fx-tag')) return
          const onThumb = !!el.closest('.thumb, .kind-thumb')
          const editable = layer.kind === 'fill' || layer.kind === 'modifier' || layer.kind === 'effect' || layer.kind === 'gradient' || layer.kind === 'gradientMap'
          if (editable && (onThumb || !styleable(layer))) onEditLayer(layer)
          else if (styleable(layer)) onLayerStyle(layer)
        }}
        onpointerdown={(e) => {
          if (e.button !== 0 || (e.target as HTMLElement).closest('button, input')) return
          select(index, e.ctrlKey || e.metaKey, e.shiftKey, layer)
          if (!e.ctrlKey && !e.metaKey && !e.shiftKey) press = { id: layer.id, y: e.clientY, pointerId: e.pointerId }
        }}
        onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); select(index, e.ctrlKey || e.metaKey, e.shiftKey) } }}
      >
        {#if layer.kind === 'group'}
          <button class="disclosure" aria-label={expanded.has(layer.id) ? t('editor.groupCollapse') : t('editor.groupExpand')} onpointerdown={(e) => e.stopPropagation()} onclick={(e) => { e.stopPropagation(); toggleGroup(layer) }}><Icon d={expanded.has(layer.id) ? 'M6 9l6 6 6-6' : 'M9 6l6 6-6 6'} size={20} /></button>
        {:else}
          <span class="disclosure-space" aria-hidden="true"></span>
        {/if}
        <button
          class="eye"
          class:off={!layer.visible}
          title={t('editor.toggleVisible')}
          onclick={(e) => {
            e.stopPropagation()
            act(t('editor.history.visibility'), () => ops.setLayerProp(doc, history, layer, 'visible', !layer.visible))
          }}
        >
          <svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true">
            <path d="M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12z" fill="none" stroke="currentColor" stroke-width="1.7" />
            {#if layer.visible}<circle cx="12" cy="12" r="3" fill="currentColor" />{/if}
          </svg>
        </button>
        {#if layer.baked}
          <canvas class="thumb" width={THUMB} height={THUMB} use:thumb={{ layer, v: layer.version, x: layer.x, y: layer.y, w: doc.width, h: doc.height }}></canvas>
        {:else if layer.kind === 'group'}
          <span class="kind-thumb" aria-hidden="true"><Icon d="M3 6h7l2 2h9v11H3z" size={18} /></span>
        {:else if layer.kind === 'fill'}
          <span class="kind-thumb color" style:background={layer.fillColor} aria-hidden="true"></span>
        {:else if layer.kind === 'modifier'}
          <span class="kind-thumb" aria-hidden="true"><Icon d="M4 12h16M12 4v16M7 7l10 10M17 7L7 17" size={18} /></span>
        {:else if layer.kind === 'effect'}
          <span class="kind-thumb" aria-hidden="true"><Icon d="M12 3l2.5 6.5L21 12l-6.5 2.5L12 21l-2.5-6.5L3 12l6.5-2.5z" size={18} /></span>
        {:else if layer.kind === 'gradient' || layer.kind === 'gradientMap'}
          <span class="kind-thumb gradient" style:background={gradientThumb(layer.gradientValue)} aria-hidden="true"></span>
        {:else if layer.kind === 'smart'}
          <!-- A double-click on the picture opens the contents, as in Photoshop. -->
          <span class="smart-thumb" role="presentation" title={t('editor.smart.badge')} ondblclick={(e) => { e.stopPropagation(); onEditLayer(layer) }}>
            <canvas class="thumb" width={THUMB} height={THUMB} use:thumb={{ layer, v: layer.version, x: layer.x, y: layer.y, w: doc.width, h: doc.height }}></canvas>
            <span class="smart-badge" aria-hidden="true"><Icon d="M4 4h10v10H4zM10 10h10v10H10z" size={10} /></span>
          </span>
        {:else if layer.kind === 'text'}
          <!-- A text layer (D-105): a T in the corner; a double-click on the picture opens the words. -->
          <span class="smart-thumb" role="presentation" title={t('editor.text.badge')} ondblclick={(e) => { e.stopPropagation(); onEditLayer(layer) }}>
            <canvas class="thumb" width={THUMB} height={THUMB} use:thumb={{ layer, v: layer.version, x: layer.x, y: layer.y, w: doc.width, h: doc.height }}></canvas>
            <span class="smart-badge" aria-hidden="true"><Icon d="M5 5h14M12 5v14" size={10} /></span>
          </span>
        {:else}
          <canvas class="thumb" width={THUMB} height={THUMB} use:thumb={{ layer, v: layer.version, x: layer.x, y: layer.y, w: doc.width, h: doc.height }}></canvas>
        {/if}
        {#if renaming === layer.id}
          <!-- svelte-ignore a11y_autofocus -->
          <input
            class="field name-edit"
            value={layer.name}
            autofocus
            onblur={(e) => rename(layer, e.currentTarget.value)}
            onkeydown={(e) => {
              if (e.key === 'Enter') rename(layer, e.currentTarget.value)
              else if (e.key === 'Escape') {
                e.stopPropagation()
                renaming = null
              }
            }}
          />
        {:else}
          <span class="name" role="presentation" ondblclick={() => layer.kind === 'raster' || layer.kind === 'group' || layer.kind === 'text' || layer.baked ? (renaming = layer.id) : onEditLayer(layer)}>{layer.name}</span>
        {/if}
        {#if layer.baked}<span class="tag muted">{t('editor.bakedTag')}</span>{/if}
        {#if layer.blend !== 'normal'}<span class="tag muted">{t(`editor.blendMode.${layer.blend}`)}</span>{/if}
        {#if layer.style && layer.style.effects.length > 0}
          <button
            class="fx-tag"
            class:off={!layer.style.enabled}
            title={t('editor.fx.badge')}
            aria-expanded={fxOpen.includes(layer.id)}
            onpointerdown={(e) => e.stopPropagation()}
            onclick={(e) => { e.stopPropagation(); fxOpen = fxOpen.includes(layer.id) ? fxOpen.filter((id) => id !== layer.id) : [...fxOpen, layer.id] }}
            ondblclick={(e) => { e.stopPropagation(); onLayerStyle(layer) }}
          >fx</button>
        {/if}
      </li>
      {#if layer.style && layer.style.effects.length > 0 && fxOpen.includes(layer.id)}
        {@const style = layer.style}
        <li class="fx-row" style:padding-left={`${30 + row.depth * 14}px`} role="presentation">
          <button class="eye" class:off={!style.enabled} title={t('editor.toggleVisible')} onclick={() => onSetStyle(layer, { ...style, enabled: !style.enabled }, t('editor.fx.step'))}>
            <svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true"><path d="M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12z" fill="none" stroke="currentColor" stroke-width="1.7" />{#if style.enabled}<circle cx="12" cy="12" r="3" fill="currentColor" />{/if}</svg>
          </button>
          <span class="fx-name" role="presentation" ondblclick={() => onLayerStyle(layer)}>{t('editor.fx.effects')}</span>
        </li>
        {#each [...style.effects].sort((a, b) => EFFECT_KINDS.indexOf(a.kind) - EFFECT_KINDS.indexOf(b.kind)) as fx (fx.uid)}
          <li class="fx-row" style:padding-left={`${46 + row.depth * 14}px`} role="presentation">
            <button class="eye" class:off={!fx.enabled} title={t('editor.toggleVisible')} onclick={() => onSetStyle(layer, { ...style, effects: style.effects.map((x) => (x.uid === fx.uid ? { ...x, enabled: !x.enabled } : x)) }, t('editor.fx.step'))}>
              <svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true"><path d="M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12z" fill="none" stroke="currentColor" stroke-width="1.7" />{#if fx.enabled}<circle cx="12" cy="12" r="3" fill="currentColor" />{/if}</svg>
            </button>
            <span class="fx-name" role="presentation" ondblclick={() => onLayerStyle(layer, `fx:${fx.uid}`)}>{t(`editor.fx.kind.${fx.kind}`)}</span>
          </li>
        {/each}
      {/if}
    {/each}
  </ul>

  <div class="layer-actions" role="toolbar" aria-label={t('editor.layers')}>
    <button class="led-key wide" title={t('editor.menu.newLayer')} aria-label={t('editor.menu.newLayer')} onclick={() => act(t('editor.menu.newLayer'), () => ops.addLayer(doc, history, new Layer(ops.uniqueName(doc, t('editor.layer')), doc.width, doc.height)))}><Icon d="M12 5v14M5 12h14" size={18} /></button>
    <button class="led-key wide" title={t('editor.newGroup')} aria-label={t('editor.newGroup')} onclick={newGroup}><Icon d="M3 6h7l2 2h9v11H3z" size={18} /></button>
    <div class="action-menu"><button class="led-key wide" title={t('editor.newModifierTip')} aria-label={t('editor.newModifierTip')} onclick={() => (createMenu = createMenu === 'modifier' ? null : 'modifier')}><Icon d="M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 3v18M12 7h4M12 11h6M12 15h5" size={18} /></button>
      {#if createMenu === 'modifier'}<div class="kind-menu iron-frame"><ul class="well kind-list" role="menu">{#each FILTERS.filter((f) => f.group === 'adjust') as def}<li><button class="item" role="menuitem" onclick={() => chooseFilter('modifier', def)}>{t(`editor.filter.${def.kind}`)}</button></li>{/each}</ul></div>{/if}
    </div>
    <div class="action-menu"><button class="led-key wide" title={t('editor.newEffectTip')} aria-label={t('editor.newEffectTip')} onclick={() => (createMenu = createMenu === 'effect' ? null : 'effect')}><Icon d="M12 3l2.5 6.5L21 12l-6.5 2.5L12 21l-2.5-6.5L3 12l6.5-2.5z" size={18} /></button>
      {#if createMenu === 'effect'}<div class="kind-menu iron-frame"><ul class="well kind-list" role="menu">{#each [CAMERA_RAW, GLITCHERY] as fx (fx.kind)}<li><button class="item" role="menuitem" onclick={() => { createMenu = null; onCreatePanelEffect(fx) }}>{t(fx.title)}</button></li>{/each}{#each EFFECT_LAYER_FILTERS as def}<li><button class="item" role="menuitem" onclick={() => chooseFilter('effect', def)}>{t(`editor.filter.${def.kind}`)}</button></li>{/each}</ul></div>{/if}
    </div>
    <div class="action-menu"><button class="led-key wide" title={t('editor.newContentTip')} aria-label={t('editor.newContentTip')} onclick={() => (createMenu = createMenu === 'content' ? null : 'content')}><Icon d="M4 5h16v14H4zM8 5v14M12 5v14M16 5v14" size={18} /></button>
      {#if createMenu === 'content'}<div class="kind-menu iron-frame"><ul class="well kind-list" role="menu">
        <li><button class="item" role="menuitem" onclick={() => createContent('fill')}>{t('editor.newColor')}</button></li>
        <li><button class="item" role="menuitem" onclick={() => createContent('gradient')}>{t('editor.gradientTip')}</button></li>
        <li><button class="item" role="menuitem" onclick={() => createContent('gradientMap')}>{t('editor.gradientMapTip')}</button></li>
      </ul></div>{/if}
    </div>
  </div>

  {#if menu}
    <div bind:this={menuNode} class="ctx-menu iron-frame" use:floating={{ x: menu.x, y: menu.y, flip: true }}>
      <div class="menu well" role="menu" aria-label={t('editor.layers')}>
        <button role="menuitem" disabled={doc.pickedLayers().length < 2} onclick={() => onMerge ? (menu = null, onMerge()) : menuAction(t('editor.context.merge'), () => ops.mergeLayersById(doc, history, doc.picked))}>{t('editor.context.merge')}</button>
        <button role="menuitem" onclick={() => menuAction(t('editor.menu.deleteLayer'), () => ops.deleteLayersById(doc, history, doc.picked, t('editor.layer')))}>{t('editor.menu.deleteLayer')}</button>
        <button role="menuitem" onclick={() => menuAction(t('editor.duplicate'), () => ops.duplicateLayersById(doc, history, doc.picked, (name) => t('editor.copyOf', { name })))}>{t('editor.duplicate')}</button>
        <button role="menuitem" onclick={() => { menu = null; renaming = active?.id ?? null }}>{t('editor.context.rename')}</button>
        {#if active && active.kind !== 'raster' && active.kind !== 'group' && active.kind !== 'smart' && !active.baked}<button role="menuitem" onclick={() => { menu = null; onEditLayer(active) }}>{t('editor.context.edit')}</button>{/if}
        {#if active && styleable(active)}<button role="menuitem" onclick={() => { menu = null; onLayerStyle(active) }}>{t('editor.fx.menu')}</button>{/if}
        {#if active?.style}<button role="menuitem" onclick={() => { menu = null; onCopyStyle() }}>{t('editor.fx.copy')}</button>{/if}
        <button role="menuitem" onclick={() => { menu = null; onPasteStyle() }}>{t('editor.fx.paste')}</button>
        {#if active?.style}<button role="menuitem" onclick={() => { menu = null; onClearStyle() }}>{t('editor.fx.clear')}</button>{/if}
        <button role="menuitem" onclick={() => { menu = null; onConvertSmart() }}>{t('editor.smart.convert')}</button>
        {#if active?.kind === 'smart'}
          <button role="menuitem" onclick={() => { menu = null; onEditLayer(active) }}>{t('editor.smart.edit')}</button>
          <button role="menuitem" onclick={() => { menu = null; onRasterize() }}>{t('editor.smart.rasterize')}</button>
        {/if}
        {#if active?.kind === 'text'}<button role="menuitem" onclick={() => { menu = null; onRasterize() }}>{t('editor.text.toLayer')}</button>{/if}
        {#if live(active)}<button role="menuitem" onclick={() => menuAction(t('editor.context.bake'), () => ops.bakeFilter(doc, history, active!))}>{t('editor.context.bake')}</button>{/if}
        <button role="menuitem" onclick={exportLayer}>{t('editor.context.exportPng')}</button>
        <button role="menuitem" onclick={() => menuAction(t('editor.menu.newLayer'), () => ops.addLayer(doc, history, new Layer(ops.uniqueName(doc, t('editor.layer')), doc.width, doc.height)))}>{t('editor.menu.newLayer')}</button>
      </div>
    </div>
  {/if}
</section>

<style>
  .layers {
    display: flex;
    flex-direction: column;
    gap: 6px;
    flex: 1;
    min-height: 0;
  }

  .props {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .opacity {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .opacity input {
    flex: 1;
  }

  .pct {
    width: 36px;
    font-family: var(--font-mono);
    font-size: var(--fs-xs);
    text-align: end;
  }

  .list {
    flex: 1;
    min-height: 80px;
    margin: 0;
    padding: 3px;
    overflow-y: auto;
    list-style: none;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 3px 4px;
    border-bottom: 1px solid var(--well-0);
    cursor: default;
    user-select: none;
  }

  .row input { user-select: text; }

  .row.active {
    background: var(--well-3);
    box-shadow: inset 3px 0 0 var(--hazard);
    color: var(--text-bright);
  }

  .row.picked:not(.active) { background: var(--well-2); }

  .row.drop-top {
    box-shadow: inset 0 2px 0 var(--hazard);
  }

  .row.drop-bottom { box-shadow: inset 0 -2px 0 var(--hazard); }
  /* Under the last row: the bottom of the whole stack. */
  .list.drop-end li:last-child { box-shadow: inset 0 -2px 0 var(--hazard); }
  .row.drop-group { box-shadow: inset 0 0 0 2px var(--hazard); }

  .eye {
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    padding: 0;
    border: 0;
    background: none;
    color: var(--text-2);
  }

  .eye.off {
    color: var(--text-3);
  }

  /* Photoshop's "fx" by a styled layer: shows and hides its effects. */
  .fx-tag {
    flex: none;
    padding: 0 4px;
    border: 1px solid var(--steel-0);
    background: var(--steel-3);
    color: var(--ink-plate);
    font: italic 700 var(--fs-sm) / 1.2 serif;
    cursor: pointer;
  }

  .fx-tag.off {
    opacity: 0.5;
  }

  .fx-row {
    display: flex;
    align-items: center;
    gap: 6px;
    min-height: 22px;
    font-size: var(--fs-sm);
  }

  .fx-row .fx-name {
    cursor: default;
    user-select: none;
  }

  .smart-thumb {
    position: relative;
    flex: none;
    display: flex;
  }

  /* Photoshop's mark of a smart object: a small sign in the thumbnail's corner. */
  .smart-badge {
    position: absolute;
    right: -2px;
    bottom: -2px;
    display: grid;
    place-items: center;
    width: 14px;
    height: 14px;
    border: 1px solid var(--steel-0);
    background: var(--steel-3);
    color: var(--ink-plate);
    pointer-events: none;
  }

  .thumb {
    flex: none;
    width: 36px;
    height: 36px;
    background-color: var(--editor-checker-light);
    background-image:
      linear-gradient(45deg, var(--editor-checker-dark) 25%, transparent 25%, transparent 75%, var(--editor-checker-dark) 75%),
      linear-gradient(45deg, var(--editor-checker-dark) 25%, transparent 25%, transparent 75%, var(--editor-checker-dark) 75%);
    background-size: 8px 8px;
    background-position: 0 0, 4px 4px;
    box-shadow: 0 0 0 1px var(--steel-0);
  }

  /* 2.5x the old 14 px arrow: easy to hit (author, 2026-11-05). */
  .disclosure,
  .disclosure-space { display: grid; place-items: center; flex: none; width: 28px; height: 36px; padding: 0; border: 0; background: none; color: var(--text-2); }
  .disclosure:hover { color: var(--text-bright); background: var(--hover); }
  .kind-thumb { display: grid; place-items: center; flex: none; width: 36px; height: 36px; color: var(--hazard); font-size: var(--fs-lg); background: var(--well-0); box-shadow: 0 0 0 1px var(--steel-0); }
  .kind-thumb.color { border: 2px solid var(--steel-0); }

  /* As long as its text, as in Photoshop: a double-click past the name opens Layer Style (D-093). */
  .name {
    flex: 0 1 auto;
    min-width: 0;
    margin-right: auto;
    overflow: hidden;
    font-size: var(--fs-sm);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .name-edit {
    flex: 1;
    min-width: 0;
    height: 22px;
  }

  .tag {
    font-size: var(--fs-2xs);
  }

  .ctx-menu { position: fixed; z-index: 60; }
  .layer-actions { position: relative; display: flex; gap: 4px; align-items: center; min-height: 32px; }
  .layer-actions > .led-key, .layer-actions > .action-menu { flex: 1; min-width: 0; }
  .layer-actions .action-menu { display: flex; }
  /* LED keys, as the tool keys (2.6.2, `.led-key` in global.css). */
  .layer-actions .led-key { width: 100%; height: 30px; }
  /* Kind menus open upward over the layer list, right-aligned with the panel, like the Editor's menus. */
  .kind-menu { position: absolute; z-index: 70; right: 0; bottom: calc(100% + 4px); min-width: 210px; }
  .kind-list { display: flex; flex-direction: column; margin: 0; padding: 4px; list-style: none; }
  .kind-list .item { display: block; width: 100%; padding: 5px 8px; border: 0; background: none; color: var(--text-1); font: inherit; text-align: start; cursor: default; }
  .kind-list .item:hover { background: var(--hover); color: var(--text-bright); }
  .menu { display: flex; flex-direction: column; min-width: 180px; padding: 3px; }
  .menu button { width: 100%; padding: 5px 9px; border: 0; background: transparent; color: var(--lcd-text); font-size: var(--fs-sm); text-align: left; cursor: pointer; }
  .menu button:hover:not(:disabled), .menu button:focus-visible { background: var(--well-3); color: var(--text-bright); box-shadow: inset 3px 0 0 var(--hazard); }
  .menu button:disabled { color: var(--text-3); cursor: default; }
</style>

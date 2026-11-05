<!--
  The Layers panel: top layer first, as in Photoshop. Eye, thumbnail, name
  (double-click to rename), lock; opacity and blend mode of the active layer
  above the list; stack actions in the row context menu. Every
  change is one undo step (core/ops.ts).
-->
<script lang="ts">
  import { ask } from '@tauri-apps/plugin-dialog'
  import Dropdown from '../../lib/components/Dropdown.svelte'
  import type { History } from '../../lib/history'
  import { errorText, t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import { toast } from '../../lib/stores/app.svelte'
  import { BLENDS, ctx2d, Layer, newCanvas, type Blend, type EditorDoc } from './core/doc.svelte'
  import * as ops from './core/ops'

  let {
    doc,
    history,
    onChange,
    beforeChange = () => {},
  }: {
    doc: EditorDoc
    history: History
    onChange: () => void
    /** Places what is still in progress on the canvas (a free transform) before the stack changes. */
    beforeChange?: () => void
  } = $props()

  const THUMB = 36
  let renaming = $state<number | null>(null)
  let anchorId = $state<number | null>(null)
  let press: { id: number; y: number; pointerId: number } | null = null
  let dragging = $state<number | null>(null)
  let dropSlot = $state<number | null>(null)
  let dropGroupId = $state<number | null>(null)
  let menu = $state<{ x: number; y: number } | null>(null)
  let menuNode = $state<HTMLDivElement>()
  let preview: { layer: Layer; original: Blend; dirty: boolean } | null = null
  let fillColor = $state('#808080')
  let expanded = $state<Set<number>>(new Set())

  const active = $derived(doc.layers[doc.active])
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
        doc.active = index
        return
      }
    }
    if (ctrl) {
      const current = doc.picked.length > 0 ? doc.picked : (doc.layer ? [doc.layer.id] : [])
      if (current.includes(layer.id) && current.length > 1) {
        doc.picked = current.filter((id) => id !== layer.id)
        const remaining = doc.layers.findIndex((item) => item.id === doc.picked.at(-1))
        doc.active = remaining >= 0 ? remaining : index
      } else {
        doc.picked = [...new Set([...current, layer.id])]
        doc.active = index
      }
    } else {
      doc.active = index
      doc.picked = [layer.id]
    }
    anchorId = layer.id
  }

  function pointerMove(e: PointerEvent): void {
    if (!press || e.pointerId !== press.pointerId) return
    if (dragging === null && Math.abs(e.clientY - press.y) < 5) return
    dragging = press.id
    const hit = document.elementFromPoint(e.clientX, e.clientY)?.closest<HTMLElement>('[data-layer-id]')
    if (!hit || !hit.closest('.layers')) { dropSlot = null; dropGroupId = null; return }
    const target = rows.find(({ layer }) => layer.id === Number(hit.dataset.layerId))?.layer
    if (target?.kind === 'group' && target.id !== dragging) {
      dropGroupId = target.id
      dropSlot = null
      return
    }
    dropGroupId = null
    const visualIndex = rows.findIndex(({ layer }) => layer.id === Number(hit.dataset.layerId))
    const bounds = hit.getBoundingClientRect()
    dropSlot = visualIndex + (e.clientY >= bounds.top + bounds.height / 2 ? 1 : 0)
  }

  function pointerUp(e: PointerEvent): void {
    if (!press || e.pointerId !== press.pointerId) return
    if (dragging !== null && dropSlot !== null) {
      const from = doc.layers.findIndex((layer) => layer.id === dragging)
      const visualFrom = doc.layers.length - 1 - from
      const visualTo = dropSlot > visualFrom ? dropSlot - 1 : dropSlot
      const to = doc.layers.length - 1 - visualTo
      if (from >= 0 && to !== from) act(t('editor.history.order'), () => ops.moveLayer(doc, history, from, to))
    } else if (dragging !== null && dropGroupId !== null) {
      const from = doc.layers.findIndex((layer) => layer.id === dragging)
      const target = doc.layers.find((layer) => layer.id === dropGroupId)
      if (from >= 0 && target?.kind === 'group' && target.id !== dragging) {
        act(t('editor.history.order'), () => {
          const [layer] = doc.layers.splice(from, 1)
          if (layer) target.children.push(layer)
          doc.active = Math.max(0, doc.layers.indexOf(target))
          doc.picked = [target.id]
          doc.changed()
        })
      }
    }
    press = null
    dragging = null
    dropSlot = null
    dropGroupId = null
  }

  function pointerCancel(e: PointerEvent): void {
    if (!press || e.pointerId !== press.pointerId) return
    press = null
    dragging = null
    dropSlot = null
    dropGroupId = null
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

  function openMenu(e: MouseEvent, index: number): void {
    e.preventDefault()
    const layer = doc.layers[index]
    if (!layer) return
    if (!doc.picked.includes(layer.id)) select(index, false, false)
    menu = { x: Math.max(0, Math.min(e.clientX, window.innerWidth - 190)), y: Math.max(0, Math.min(e.clientY, window.innerHeight - 212)) }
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
    const canvas = newCanvas(doc.width, doc.height)
    const g = ctx2d(canvas)
    g.globalAlpha = layer.opacity
    g.drawImage(layer.canvas, layer.x, layer.y)
    try {
      const blob = await new Promise<Blob>((resolve, reject) => canvas.toBlob((value) => value ? resolve(value) : reject(new Error('toBlob failed')), 'image/png'))
      const staged = await ipc.editorPutPng(blob, `${layer.name}.png`)
      const args = { staged, source: null, tool: 'editor' as const, width: doc.width, height: doc.height, overwrite: false }
      let result = await ipc.saveResult(args)
      if (result.kind === 'exists') {
        const overwrite = await ask(t('result.exists', { path: result.path }), { kind: 'warning', okLabel: t('action.overwrite') })
        if (!overwrite) return
        result = await ipc.saveResult({ ...args, overwrite: true })
      }
      toast(t('result.saved', { path: result.path }))
    } catch (error) {
      toast(errorText(ipc.asMoryError(error)))
    }
  }

  function newGroup(): void {
    const selected = doc.pickedLayers()
    if (selected.length < 1) return
    act(t('editor.newGroup'), () => ops.groupPicked(doc, history, t('editor.newGroup')))
  }

  function newFill(): void {
    act(t('editor.newFill'), () => ops.addFillLayer(doc, history, t('editor.newFill'), fillColor))
  }

  function newSpecial(kind: 'modifier' | 'effect'): void {
    const layer = new Layer(kind === 'modifier' ? t('editor.newModifier') : t('editor.newEffect'), doc.width, doc.height)
    layer.kind = kind
    layer.filterKind = kind === 'modifier' ? 'brightness' : 'blur'
    act(kind === 'modifier' ? t('editor.newModifier') : t('editor.newEffect'), () => ops.addLayer(doc, history, layer))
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
    if (e.key === 'Escape') { menu = null; return }
    if (!(e.ctrlKey || e.metaKey) || e.key.toLowerCase() !== 'g') return
    e.preventDefault()
    if (e.shiftKey) act(t('editor.ungroup'), () => ops.ungroupPicked(doc, history))
    else newGroup()
  }}
  onpointermove={pointerMove}
  onpointerup={pointerUp}
  onpointercancel={pointerCancel}
  onpointerdown={(e) => { if (menu && !menuNode?.contains(e.target as Node)) menu = null }}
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
        options={BLENDS.map((b) => ({ value: b, label: t(`editor.blendMode.${b}`) }))}
        onChange={commitBlend}
        onPreview={previewBlend}
      />
      <label class="opacity" title={t('editor.opacity')}>
        <span class="label">{t('editor.opacityShort')}</span>
        <input
          type="range"
          min="0"
          max="100"
          value={Math.round(active.opacity * 100)}
          oninput={(e) => act(t('editor.history.opacity'), () => ops.setLayerProp(doc, history, active, 'opacity', Number(e.currentTarget.value) / 100))}
        />
        <span class="pct">{Math.round(active.opacity * 100)}%</span>
      </label>
    </div>
  {/if}

  <ul class="list well" role="listbox" aria-label={t('editor.layers')}>
    {#each rows as row (row.layer.id)}
      {@const layer = row.layer}
      {@const index = row.index}
      <li
        class="row"
        style:padding-left={`${4 + row.depth * 14}px`}
        class:active={index === doc.active}
        class:picked={doc.picked.includes(layer.id) || (doc.picked.length === 0 && index === doc.active)}
        class:drop-top={dragging !== null && dropSlot === rows.findIndex((row) => row.layer.id === layer.id)}
        class:drop-bottom={dragging !== null && dropSlot === rows.findIndex((row) => row.layer.id === layer.id) + 1}
        class:drop-group={dropGroupId === layer.id}
        data-layer-id={layer.id}
        role="option"
        tabindex="0"
        aria-selected={doc.picked.includes(layer.id) || (doc.picked.length === 0 && index === doc.active)}
        oncontextmenu={(e) => openMenu(e, index)}
        onpointerdown={(e) => {
          if (e.button !== 0 || (e.target as HTMLElement).closest('button, input')) return
          select(index, e.ctrlKey || e.metaKey, e.shiftKey, layer)
          if (!e.ctrlKey && !e.metaKey && !e.shiftKey) press = { id: layer.id, y: e.clientY, pointerId: e.pointerId }
        }}
        onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); select(index, e.ctrlKey || e.metaKey, e.shiftKey) } }}
      >
        {#if layer.kind === 'group'}
          <button class="disclosure" aria-label={expanded.has(layer.id) ? t('editor.groupCollapse') : t('editor.groupExpand')} onclick={(e) => { e.stopPropagation(); toggleGroup(layer) }}>{expanded.has(layer.id) ? '▾' : '▸'}</button>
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
        {#if layer.kind === 'group'}
          <span class="kind-thumb" aria-hidden="true">▣</span>
        {:else if layer.kind === 'fill'}
          <span class="kind-thumb color" style:background={layer.fillColor} aria-hidden="true"></span>
        {:else if layer.kind === 'modifier'}
          <span class="kind-thumb" aria-hidden="true">◐</span>
        {:else if layer.kind === 'effect'}
          <span class="kind-thumb" aria-hidden="true">◇</span>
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
          <span class="name" role="presentation" ondblclick={() => (renaming = layer.id)}>{layer.name}</span>
        {/if}
        {#if layer.blend !== 'normal'}<span class="tag muted">{t(`editor.blendMode.${layer.blend}`)}</span>{/if}
        <button
          class="lock"
          class:on={layer.locked}
          title={t('editor.toggleLock')}
          onclick={(e) => {
            e.stopPropagation()
            act(t('editor.history.lock'), () => ops.setLayerProp(doc, history, layer, 'locked', !layer.locked))
          }}
        >
          <svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true">
            <path d={layer.locked ? 'M6 11h12v9H6zM8 11V8a4 4 0 0 1 8 0v3' : 'M6 11h12v9H6zM8 11V8a4 4 0 0 1 7.5-2'} fill="none" stroke="currentColor" stroke-width="1.7" />
          </svg>
        </button>
      </li>
    {/each}
  </ul>

  <div class="layer-actions" role="toolbar" aria-label={t('editor.layers')}>
    <button class="btn" title={t('editor.menu.newLayer')} aria-label={t('editor.menu.newLayer')} onclick={() => act(t('editor.menu.newLayer'), () => ops.addLayer(doc, history, new Layer(ops.uniqueName(doc, t('editor.layer')), doc.width, doc.height)))}>＋</button>
    <button class="btn" title={t('editor.newGroupTip')} aria-label={t('editor.newGroupTip')} onclick={newGroup}>▣</button>
    <button class="btn" title={t('editor.newModifierTip')} aria-label={t('editor.newModifierTip')} onclick={() => newSpecial('modifier')}>◐</button>
    <button class="btn" title={t('editor.newEffectTip')} aria-label={t('editor.newEffectTip')} onclick={() => newSpecial('effect')}>◇</button>
    <input class="fill-color" type="color" bind:value={fillColor} title={t('editor.newFillTip')} aria-label={t('editor.newFillTip')} />
    <button class="btn" title={t('editor.newFillTip')} aria-label={t('editor.newFillTip')} onclick={newFill}>■</button>
    <span class="future-slot" aria-hidden="true"></span><span class="future-slot" aria-hidden="true"></span>
  </div>

  {#if menu}
    <div bind:this={menuNode} class="ctx-menu iron-frame" style:left={`${menu.x}px`} style:top={`${menu.y}px`}>
      <div class="menu well" role="menu" aria-label={t('editor.layers')}>
        <button role="menuitem" disabled={doc.pickedLayers().length < 2} onclick={() => menuAction(t('editor.context.merge'), () => ops.mergeLayersById(doc, history, doc.picked))}>{t('editor.context.merge')}</button>
        <button role="menuitem" onclick={() => menuAction(t('editor.menu.deleteLayer'), () => ops.deleteLayersById(doc, history, doc.picked, t('editor.layer')))}>{t('editor.menu.deleteLayer')}</button>
        <button role="menuitem" onclick={() => menuAction(t('editor.duplicate'), () => ops.duplicateLayersById(doc, history, doc.picked, (name) => t('editor.copyOf', { name })))}>{t('editor.duplicate')}</button>
        <button role="menuitem" onclick={() => { menu = null; renaming = active?.id ?? null }}>{t('editor.context.rename')}</button>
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
  .row.drop-group { box-shadow: inset 0 0 0 2px var(--hazard); }

  .eye,
  .lock {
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

  .lock {
    color: var(--text-3);
  }

  .lock.on {
    color: var(--hazard);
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

  .disclosure,
  .disclosure-space { flex: none; width: 14px; height: 22px; padding: 0; border: 0; background: none; color: var(--text-2); text-align: center; }
  .kind-thumb { display: grid; place-items: center; flex: none; width: 36px; height: 36px; color: var(--hazard); font-size: var(--fs-lg); background: var(--well-0); box-shadow: 0 0 0 1px var(--steel-0); }
  .kind-thumb.color { border: 2px solid var(--steel-0); }

  .name {
    flex: 1;
    min-width: 0;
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
  .layer-actions { display: flex; gap: 4px; align-items: center; min-height: 32px; }
  .layer-actions .btn { width: 30px; padding: 0; }
  .fill-color { width: 30px; height: 28px; padding: 2px; border: 1px solid var(--steel-0); background: var(--well-0); }
  .future-slot { width: 30px; height: 28px; border: 1px dashed var(--steel-1); opacity: 0.4; }
  .menu { display: flex; flex-direction: column; min-width: 180px; padding: 3px; }
  .menu button { width: 100%; padding: 5px 9px; border: 0; background: transparent; color: var(--lcd-text); font-size: var(--fs-sm); text-align: left; cursor: pointer; }
  .menu button:hover:not(:disabled), .menu button:focus-visible { background: var(--well-3); color: var(--text-bright); box-shadow: inset 3px 0 0 var(--hazard); }
  .menu button:disabled { color: var(--text-3); cursor: default; }
</style>

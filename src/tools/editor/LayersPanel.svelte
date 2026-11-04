<!--
  The Layers panel: top layer first, as in Photoshop. Eye, thumbnail, name
  (double-click to rename), lock; opacity and blend mode of the active layer
  above the list; new / duplicate / merge down / delete below it. Every
  change is one undo step (core/ops.ts).
-->
<script lang="ts">
  import Dropdown from '../../lib/components/Dropdown.svelte'
  import type { History } from '../../lib/history'
  import { t } from '../../lib/i18n/index.svelte'
  import { BLENDS, ctx2d, Layer, type Blend, type EditorDoc } from './core/doc.svelte'
  import * as ops from './core/ops'

  let { doc, history, onChange }: { doc: EditorDoc; history: History; onChange: () => void } = $props()

  const THUMB = 36
  let renaming = $state<number | null>(null)
  let dragFrom = $state<number | null>(null)
  let dropAt = $state<number | null>(null)

  const active = $derived(doc.layers[doc.active])
  /** Top first. */
  const rows = $derived(doc.layers.map((layer, index) => ({ layer, index })).reverse())

  /** The other fields are there so the action re-draws when the pixels, place or document size change. */
  function thumb(canvas: HTMLCanvasElement, arg: { layer: Layer; v: number; x: number; y: number; w: number; h: number }): { update: (a: typeof arg) => void } {
    const draw = ({ layer: l }: typeof arg) => {
      const g = ctx2d(canvas)
      g.clearRect(0, 0, THUMB, THUMB)
      // The layer as it sits in the document, scaled to fit.
      const s = Math.min(THUMB / doc.width, THUMB / doc.height)
      const ox = (THUMB - doc.width * s) / 2
      const oy = (THUMB - doc.height * s) / 2
      g.save()
      g.beginPath()
      g.rect(ox, oy, doc.width * s, doc.height * s)
      g.clip()
      g.imageSmoothingQuality = 'high'
      g.drawImage(l.canvas, ox + l.x * s, oy + l.y * s, l.width * s, l.height * s)
      g.restore()
    }
    draw(arg)
    return { update: draw }
  }

  function act(fn: () => void): void {
    fn()
    onChange()
  }

  function rename(layer: Layer, name: string): void {
    renaming = null
    const n = name.trim()
    if (n) act(() => ops.setLayerProp(doc, history, layer, 'name', n))
  }

  function onDrop(): void {
    if (dragFrom !== null && dropAt !== null && dragFrom !== dropAt) {
      const from = dragFrom
      const to = dropAt
      act(() => ops.moveLayer(doc, history, from, to))
    }
    dragFrom = null
    dropAt = null
  }
</script>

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
        onChange={(v: Blend) => act(() => ops.setLayerProp(doc, history, active, 'blend', v))}
      />
      <label class="opacity" title={t('editor.opacity')}>
        <span class="label">{t('editor.opacityShort')}</span>
        <input
          type="range"
          min="0"
          max="100"
          value={Math.round(active.opacity * 100)}
          oninput={(e) => act(() => ops.setLayerProp(doc, history, active, 'opacity', Number(e.currentTarget.value) / 100))}
        />
        <span class="pct">{Math.round(active.opacity * 100)}%</span>
      </label>
    </div>
  {/if}

  <ul class="list well" role="listbox" aria-label={t('editor.layers')}>
    {#each rows as { layer, index } (layer.id)}
      <li
        class="row"
        class:active={index === doc.active}
        class:drop={dropAt === index && dragFrom !== null && dragFrom !== index}
        role="option"
        aria-selected={index === doc.active}
        draggable={renaming !== layer.id}
        ondragstart={() => (dragFrom = index)}
        ondragover={(e) => {
          e.preventDefault()
          dropAt = index
        }}
        ondrop={onDrop}
        ondragend={() => {
          dragFrom = null
          dropAt = null
        }}
        onpointerdown={() => (doc.active = index)}
      >
        <button
          class="eye"
          class:off={!layer.visible}
          title={t('editor.toggleVisible')}
          onclick={(e) => {
            e.stopPropagation()
            act(() => ops.setLayerProp(doc, history, layer, 'visible', !layer.visible))
          }}
        >
          <svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true">
            <path d="M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12z" fill="none" stroke="currentColor" stroke-width="1.7" />
            {#if layer.visible}<circle cx="12" cy="12" r="3" fill="currentColor" />{/if}
          </svg>
        </button>
        <canvas class="thumb" width={THUMB} height={THUMB} use:thumb={{ layer, v: layer.version, x: layer.x, y: layer.y, w: doc.width, h: doc.height }}></canvas>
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
            act(() => ops.setLayerProp(doc, history, layer, 'locked', !layer.locked))
          }}
        >
          <svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true">
            <path d={layer.locked ? 'M6 11h12v9H6zM8 11V8a4 4 0 0 1 8 0v3' : 'M6 11h12v9H6zM8 11V8a4 4 0 0 1 7.5-2'} fill="none" stroke="currentColor" stroke-width="1.7" />
          </svg>
        </button>
      </li>
    {/each}
  </ul>

  <div class="buttons">
    <button class="btn" title={t('editor.menu.newLayer')} onclick={() => act(() => ops.addLayer(doc, history, new Layer(ops.uniqueName(doc, t('editor.layer')), doc.width, doc.height)))}>+</button>
    <button class="btn" title={t('editor.duplicate')} disabled={!active} onclick={() => active && act(() => ops.addLayer(doc, history, active.clone(t('editor.copyOf', { name: active.name }))))}>⧉</button>
    <button class="btn" title={t('editor.menu.mergeDown')} disabled={doc.active === 0} onclick={() => act(() => ops.mergeDown(doc, history))}>⤓</button>
    <button class="btn" title={t('editor.moveUp')} disabled={doc.active >= doc.layers.length - 1} onclick={() => act(() => ops.moveLayer(doc, history, doc.active, doc.active + 1))}>▲</button>
    <button class="btn" title={t('editor.moveDown')} disabled={doc.active === 0} onclick={() => act(() => ops.moveLayer(doc, history, doc.active, doc.active - 1))}>▼</button>
    <button class="btn" title={t('editor.menu.deleteLayer')} disabled={doc.layers.length < 2} onclick={() => act(() => ops.deleteLayer(doc, history))}>✕</button>
  </div>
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
  }

  .row.active {
    background: var(--well-3);
    box-shadow: inset 3px 0 0 var(--hazard);
    color: var(--text-bright);
  }

  .row.drop {
    box-shadow: inset 0 2px 0 var(--hazard);
  }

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

  .buttons {
    display: flex;
    gap: 3px;
  }

  .buttons .btn {
    flex: 1;
    height: 26px;
    padding: 0;
  }
</style>

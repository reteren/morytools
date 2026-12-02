<!--
  PDF Editor's page thumbnails (docs/tools/pdf-editor.md, "Интерфейс"):
  click / Ctrl / Shift to select, drag to reorder (pointer events: HTML5
  drag and drop is taken by the window's file drop in WebView2), double
  click to open the page, right click for the page menu.
-->
<script lang="ts">
  import SawSpinner from '../../lib/components/SawSpinner.svelte'
  import { t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import type { PdfPage } from '../../lib/types'
  import { modKey } from '../../lib/keys'
  import { entrySize, type PlanEntry } from './pdf'

  let {
    plan,
    selected = $bindable(),
    thumbOf,
    pagesOf,
    disabled = false,
    onMove,
    onOpen,
    onMenu,
    onAdd,
    fileDropAt = null,
  }: {
    plan: PlanEntry[]
    /** Keys of the selected entries. */
    selected: Set<string>
    thumbOf: (entry: PlanEntry) => string | null
    pagesOf: (path: string) => PdfPage[] | undefined
    disabled?: boolean
    /** Move these keys so they start at `index` of the plan without them. */
    onMove: (keys: string[], index: number) => void
    onOpen: (index: number) => void
    onMenu: (index: number, x: number, y: number) => void
    /** The "+" card: add files after the last page. */
    onAdd: () => void
    /** Files dragged from outside would land before this plan entry. */
    fileDropAt?: number | null
  } = $props()

  const CARD = 150
  let grid: HTMLDivElement
  let anchor = $state<string | null>(null)
  let drag = $state<{ keys: string[]; pointerId: number; x: number; y: number; moving: boolean } | null>(null)
  /** Where a drop would land: before the plan entry at this index. */
  let dropAt = $state<number | null>(null)
  const gap = $derived(dropAt ?? fileDropAt)

  function select(e: MouseEvent, key: string, i: number): void {
    const next = new Set(selected)
    if (e.shiftKey && anchor) {
      const a = plan.findIndex((p) => p.key === anchor)
      const [from, to] = a < i ? [a, i] : [i, a]
      if (!modKey(e)) next.clear()
      for (let k = from; k <= to; k++) next.add(plan[k]!.key)
    } else if (e.ctrlKey || e.metaKey) {
      if (next.has(key)) next.delete(key)
      else next.add(key)
      anchor = key
    } else {
      next.clear()
      next.add(key)
      anchor = key
    }
    selected = next
  }

  function down(e: PointerEvent, key: string, i: number): void {
    if (e.button === 2) {
      if (!selected.has(key)) {
        selected = new Set([key])
        anchor = key
      }
      return
    }
    if (e.button !== 0 || disabled) return
    if (!selected.has(key) || modKey(e) || e.shiftKey) select(e, key, i)
    const keys = plan.filter((p) => selected.has(p.key)).map((p) => p.key)
    drag = { keys, pointerId: e.pointerId, x: e.clientX, y: e.clientY, moving: false }
    ;(e.currentTarget as HTMLElement).setPointerCapture(e.pointerId)
  }

  /** The gap the pointer is over: before the card it is left of, or after the last. */
  function gapAt(x: number, y: number): number {
    const cards = [...grid.querySelectorAll<HTMLElement>('[data-index]')]
    let best = plan.length
    let bestDist = Infinity
    for (const card of cards) {
      const r = card.getBoundingClientRect()
      if (y < r.top - 8 || y > r.bottom + 8) continue
      const i = Number(card.dataset.index)
      const left = Math.abs(x - r.left)
      const right = Math.abs(x - r.right)
      if (left < bestDist) {
        bestDist = left
        best = i
      }
      if (right < bestDist) {
        bestDist = right
        best = i + 1
      }
    }
    return best
  }

  /** Where files dropped at this point go in the plan. */
  export function dropIndex(x: number, y: number): number {
    return gapAt(x, y)
  }

  function move(e: PointerEvent): void {
    if (!drag || e.pointerId !== drag.pointerId) return
    if (!drag.moving && Math.hypot(e.clientX - drag.x, e.clientY - drag.y) < 6) return
    drag.moving = true
    dropAt = gapAt(e.clientX, e.clientY)
  }

  function up(e: PointerEvent, key: string, i: number): void {
    if (!drag || e.pointerId !== drag.pointerId) return
    const { keys, moving } = drag
    drag = null
    const at = dropAt
    dropAt = null
    if (!moving) {
      // A plain click on an already selected page narrows the selection to it.
      if (!modKey(e) && !e.shiftKey && selected.size > 1) select(e, key, i)
      return
    }
    if (at === null) return
    // The index among the entries that are not moving.
    const before = plan.slice(0, at).filter((p) => !keys.includes(p.key)).length
    onMove(keys, before)
  }

  function contextMenu(e: MouseEvent, i: number): void {
    e.preventDefault()
    onMenu(i, e.clientX, e.clientY)
  }
</script>

<div class="grid" bind:this={grid} role="listbox" aria-multiselectable="true" aria-label={t('pdf.pages')}>
  {#each plan as entry, i (entry.key)}
    {@const size = entrySize(entry, pagesOf)}
    {@const thumb = thumbOf(entry)}
    {@const rotate = entry.source.kind === 'page' ? entry.source.rotate : 0}
    <div
      class="card"
      class:selected={selected.has(entry.key)}
      class:dragging={drag?.moving && drag.keys.includes(entry.key)}
      data-index={i}
      role="option"
      aria-selected={selected.has(entry.key)}
      tabindex="-1"
      onpointerdown={(e) => down(e, entry.key, i)}
      onpointermove={move}
      onpointerup={(e) => up(e, entry.key, i)}
      onpointercancel={() => { drag = null; dropAt = null }}
      ondblclick={() => onOpen(i)}
      oncontextmenu={(e) => contextMenu(e, i)}
    >
      {#if gap === i}<span class="drop before"></span>{/if}
      {#if gap === plan.length && i === plan.length - 1}<span class="drop after"></span>{/if}
      <div class="sheet" style:--s="{CARD - 16}px">
        {#if entry.source.kind === 'blank'}
          <span class="blank" style:aspect-ratio="{size.width} / {size.height}"></span>
        {:else if thumb}
          <img
            src={ipc.fileUrl(thumb)}
            alt=""
            draggable="false"
            style:transform="rotate({rotate}deg)"
          />
        {:else}
          <span class="loading"><SawSpinner size={16} spill={10} throwAngle={205} /></span>
        {/if}
      </div>
      <span class="num small">
        {i + 1}
        {#if rotate % 360 !== 0}<span class="muted">· {((rotate % 360) + 360) % 360}°</span>{/if}
      </span>
    </div>
  {/each}
  <button class="card add" title={t('pdf.addPages')} aria-label={t('pdf.addPages')} {disabled} onclick={onAdd}>
    <span class="sheet" style:--s="{CARD - 16}px"><span class="plus">+</span></span>
  </button>
</div>

<style>
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(150px, 1fr));
    gap: 12px;
    align-content: start;
    padding: 16px;
    user-select: none;
  }

  .card {
    position: relative;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    padding: 8px;
    border: 0;
    cursor: grab;
    touch-action: none;
  }

  .card:hover {
    background: var(--well-2);
  }

  /* Selected like a lit playlist row: brighter slot, hazard frame. */
  .card.selected {
    background: var(--well-3);
    box-shadow: inset 0 0 0 2px var(--hazard);
    color: var(--text-bright);
  }

  .card.dragging {
    opacity: 0.4;
  }

  .sheet {
    display: flex;
    align-items: center;
    justify-content: center;
    width: var(--s);
    height: var(--s);
  }

  .sheet img {
    max-width: var(--s);
    max-height: var(--s);
    box-shadow: var(--pdf-paper-shadow);
    background: var(--pdf-paper);
  }

  .blank {
    max-width: var(--s);
    max-height: var(--s);
    height: var(--s);
    background: var(--pdf-paper);
    box-shadow: var(--pdf-paper-shadow);
  }

  .add {
    color: var(--text-2);
    background: none;
    cursor: pointer;
  }

  .add .plus {
    display: grid;
    place-items: center;
    width: 70%;
    height: 90%;
    border: 1px dashed var(--well-3);
    font-size: var(--fs-xl);
  }

  .add:hover:not(:disabled) {
    color: var(--text-1);
  }

  .add:hover:not(:disabled) .plus {
    border-color: var(--hazard);
  }

  .num {
    font-variant-numeric: tabular-nums;
  }

  .small {
    font-size: var(--fs-sm);
  }

  .drop {
    position: absolute;
    top: 8px;
    bottom: 8px;
    width: 3px;
    background: var(--hazard);
  }

  .drop.before {
    left: -8px;
  }

  .drop.after {
    right: -8px;
  }
</style>

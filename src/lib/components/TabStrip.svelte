<!--
  A strip of tabs: the open tools in the tool header (ToolTabs, D-070) and the
  open pictures of the Editor (D-104). Click to pick, × or a middle click to
  close, drag to move a tab; the wheel scrolls a strip that does not fit.
  With `current` given its tab is lit and the others stand back; without it
  every tab is lit alike. What a tab stands for, and what closing it asks, is
  the caller's.
-->
<script lang="ts">
  import { tick } from 'svelte'
  import { flip, type AnimationConfig, type FlipParams } from 'svelte/animate'
  import Icon from './Icon.svelte'

  interface Item {
    id: string
    name: string
    icon: string
    /** Shown on hover, when the name alone is not the whole story. */
    hint?: string
    /** A star after the name: work that is not saved. */
    dirty?: boolean
  }

  interface Props {
    items: Item[]
    /** The tab that is on screen; left out when none of them is. */
    current?: string
    label: string
    closeLabel: string
    /** Nothing can be picked now (a dialog or a job holds what is on screen). */
    waiting?: boolean
    onPick: (id: string) => void
    onClose: (id: string) => void
    /** A drag: put `id` in front of `before`, or last when null. */
    onMove: (id: string, before: string | null) => void
  }

  let { items, current, label, closeLabel, waiting = false, onPick, onClose, onMove }: Props = $props()

  let strip: HTMLDivElement | undefined = $state()

  /**
   * flip, except for a strip that is hidden or shown again. Every tool page
   * has its own strip and a tool in the background is display: none (D-053),
   * so its strip measures 0 × 0: flip divided by that and every tab change
   * built `scale(Infinity)` keyframes for each hidden strip (3.3.4).
   */
  function slide(node: Element, rects: { from: DOMRect; to: DOMRect }, params: FlipParams): AnimationConfig {
    if (!rects.from.width || !rects.to.width) return { duration: 0 }
    return flip(node, rects, params)
  }

  let moreLeft = $state(false)
  let moreRight = $state(false)

  function edges(): void {
    if (!strip) return
    moreLeft = strip.scrollLeft > 1
    moreRight = strip.scrollLeft + strip.clientWidth < strip.scrollWidth - 1
  }

  $effect(() => {
    if (!strip) return
    const ro = new ResizeObserver(edges)
    ro.observe(strip)
    return () => ro.disconnect()
  })

  $effect(() => {
    void items.map((it) => it.name + (it.dirty ? '*' : ''))
    edges()
  })

  // The lit tab is brought into a strip that does not fit; the edge tabs hide
  // behind is faded over 32 px.
  $effect(() => {
    if (!strip || current === undefined) return
    const el = strip.querySelector<HTMLElement>(`.tab[data-id="${CSS.escape(current)}"]`)
    if (!el) return
    const box = strip.getBoundingClientRect()
    const r = el.getBoundingClientRect()
    if (r.left < box.left + 32) strip.scrollLeft -= box.left + 32 - r.left
    else if (r.right > box.right - 32) strip.scrollLeft += r.right - box.right + 32
  })

  /** A mouse wheel scrolls a strip that does not fit sideways. */
  function wheel(e: WheelEvent): void {
    if (!strip || strip.scrollWidth <= strip.clientWidth) return
    strip.scrollLeft += e.deltaY || e.deltaX
    e.preventDefault()
  }

  // ---- dragging a tab to another place ----------------------------------------
  // Window listeners, not pointer capture: the keyed list moves the dragged
  // node in the DOM as it passes its neighbours, which would drop a capture.

  type Drag = { id: string; el: HTMLElement; startX: number; grab: number; moved: boolean }
  let drag: Drag | null = null
  let dragId: string | null = $state(null)
  let dragX = $state(0)
  /** A drag ends with a click on the tab under it; that click must not switch tabs. */
  let swallowClick = false

  function down(e: PointerEvent, id: string): void {
    if (e.button !== 0 || (e.target as Element).closest('.close')) return
    const el = e.currentTarget as HTMLElement
    drag = { id, el, startX: e.clientX, grab: e.clientX - el.getBoundingClientRect().left, moved: false }
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', up)
    window.addEventListener('pointercancel', up)
  }

  async function move(e: PointerEvent): Promise<void> {
    const d = drag
    if (!d || !strip) return
    if (!d.moved) {
      if (Math.abs(e.clientX - d.startX) < 5) return
      d.moved = true
      dragId = d.id
    }
    const box = strip.getBoundingClientRect()
    // Where the tab's left edge should be, kept inside the strip.
    const want = Math.max(box.left, Math.min(e.clientX - d.grab, box.right - d.el.offsetWidth))
    const centre = want + d.el.offsetWidth / 2
    let before: string | null = null
    for (const other of strip.querySelectorAll<HTMLElement>('.tab')) {
      if (other === d.el) continue
      const r = other.getBoundingClientRect()
      if (r.left + r.width / 2 >= centre) {
        before = other.dataset.id ?? null
        break
      }
    }
    onMove(d.id, before)
    await tick()
    if (drag !== d) return
    // Its slot now, without the shift it is drawn with.
    dragX = want - (d.el.getBoundingClientRect().left - dragX)
  }

  function up(): void {
    if (drag?.moved) swallowClick = true
    drag = null
    dragId = null
    dragX = 0
    window.removeEventListener('pointermove', move)
    window.removeEventListener('pointerup', up)
    window.removeEventListener('pointercancel', up)
    setTimeout(() => (swallowClick = false))
  }

  $effect(() => up)

  function pick(e: MouseEvent & { currentTarget: HTMLElement }, id: string): void {
    // Clicked, not picked from the keyboard: the next key is for the page, and
    // must not light the focus frame of a tab nobody is tabbing through.
    if (e.detail > 0) e.currentTarget.blur()
    if (!swallowClick) onPick(id)
  }

  function auxClick(e: MouseEvent, id: string): void {
    if (e.button !== 1) return
    e.preventDefault()
    onClose(id)
  }
</script>

<div
  class="tabs"
  class:dragging={dragId !== null}
  class:more-left={moreLeft}
  class:more-right={moreRight}
  class:one-lit={current !== undefined}
  class:waiting
  bind:this={strip}
  role="tablist"
  aria-label={label}
  inert={waiting}
  onwheel={wheel}
  onscroll={edges}
>
  {#each items as item (item.id)}
    <div
      class="tab well"
      data-id={item.id}
      class:lit={item.id === current}
      class:lifted={item.id === dragId}
      style:transform={item.id === dragId ? `translateX(${dragX}px)` : null}
      role="presentation"
      animate:slide={{ duration: item.id === dragId ? 0 : 120 }}
      onpointerdown={(e) => down(e, item.id)}
      onauxclick={(e) => auxClick(e, item.id)}
    >
      <button
        class="pick"
        role="tab"
        aria-selected={item.id === current}
        title={item.hint}
        onmousedown={(e) => e.button === 1 && e.preventDefault()}
        onclick={(e) => pick(e, item.id)}
      >
        <span class="glyph"><Icon d={item.icon} size={14} /></span>
        <span class="name">{item.name}</span>{#if item.dirty}<span class="star">*</span>{/if}
      </button>
      <button class="close" aria-label={closeLabel} title={closeLabel} onclick={() => onClose(item.id)}>
        <svg width="8" height="8" viewBox="0 0 8 8" aria-hidden="true">
          <path d="M1 1l6 6M7 1L1 7" stroke="currentColor" stroke-width="1.5" />
        </svg>
      </button>
    </div>
  {/each}
</div>

<style>
  .tabs {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: 1;
    min-width: 0;
    height: 100%;
    overflow-x: auto;
    overflow-y: hidden;
    scrollbar-width: none;
  }

  .tabs.dragging {
    user-select: none;
  }

  .tabs.waiting {
    opacity: 0.45;
  }

  /* Tabs that do not fit fade out at the edge they are hidden behind. */
  .tabs.more-left {
    mask-image: linear-gradient(to right, transparent, #000 32px);
  }

  .tabs.more-right {
    mask-image: linear-gradient(to left, transparent, #000 32px);
  }

  .tabs.more-left.more-right {
    mask-image: linear-gradient(to right, transparent, #000 32px, #000 calc(100% - 32px), transparent);
  }

  .tabs::-webkit-scrollbar {
    display: none;
  }

  /* A small readout per tool, a sibling of the title display, lit like it:
     white letters, a yellow glyph, on the home screen and in every tool
     alike (2.9.1 and 3.0.0, author: in a tool they went grey). */
  .tab {
    display: flex;
    align-items: center;
    flex: none;
    max-width: 200px;
    height: 24px;
    color: var(--lcd-text);
  }

  /* The picture on screen has a lit bar under its name (D-104); the others
     stand back, their glyph out. */
  .one-lit .tab:not(.lit) {
    color: var(--lcd-dim);
  }

  .one-lit .tab:not(.lit) .glyph {
    color: var(--lcd-faint);
  }

  .tab.lit {
    box-shadow: inset 0 -2px 0 var(--hazard), var(--sunken);
  }

  /* The tab in hand floats over its neighbours. */
  .tab.lifted {
    position: relative;
    z-index: 1;
    color: var(--lcd-text);
    box-shadow: var(--sunken), 0 0 0 1px var(--hazard);
  }

  .pick {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: 1;
    min-width: 0;
    height: 100%;
    padding: 0 4px 0 7px;
    border: 0;
    background: none;
    color: inherit;
    font: inherit;
    font-size: var(--fs-2xs);
    font-weight: 700;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    cursor: default;
  }

  .glyph {
    display: inline-grid;
    flex: none;
    color: var(--hazard);
  }

  .name {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  /* Outside the name, so a long one never hides it. */
  .star {
    flex: none;
    margin-inline-start: -3px;
    color: var(--hazard);
  }

  .tab:hover,
  .one-lit .tab:not(.lit):hover {
    color: var(--text-bright);
  }

  .pick:focus-visible,
  .close:focus-visible {
    outline: 1px solid var(--lcd-text);
    outline-offset: -2px;
  }

  .close {
    display: grid;
    place-items: center;
    flex: none;
    width: 18px;
    height: 18px;
    margin-inline-end: 3px;
    padding: 0;
    border: 0;
    background: none;
    color: inherit;
    opacity: 0;
    cursor: default;
  }

  /* The × shows on the tab under the pointer. */
  .tab:hover .close,
  .close:focus-visible {
    opacity: 0.75;
  }

  .close:hover {
    color: var(--hazard);
    opacity: 1;
  }

  /* ---- Simple design (D-072) -------------------------------------------- */
  :global(:root[data-design='simple']) .tab {
    border-radius: var(--r-sm);
  }

  :global(:root[data-design='simple']) .glyph,
  :global(:root[data-design='simple']) .star {
    color: var(--accent);
  }

  :global(:root[data-design='simple']) .one-lit .tab:not(.lit) .glyph {
    color: var(--lcd-faint);
  }

  :global(:root[data-design='simple']) .tab.lit {
    box-shadow: inset 0 -2px 0 var(--accent), var(--sunken);
  }
</style>

<!--
  Tabs of the open tools (D-070), in the tool header between the title display
  and the vent. Every tool opened since start is a small readout here: click
  to switch, × or a middle click to close (the tool is unmounted and forgets
  its work; the Editor asks first when its picture is not saved).
  Ctrl+Tab / Ctrl+Shift+Tab and Ctrl+PageDown / PageUp switch, Ctrl+W closes
  (App.svelte). The tool on screen has no tab here: its name is on the
  display. Tabs keep their order; dragging a tab moves it (app.tabOrder).
  The same strip stands on the home screen, in the tab bay (Home.svelte).
-->
<script lang="ts">
  import { tick } from 'svelte'
  import { flip, type AnimationConfig, type FlipParams } from 'svelte/animate'
  import Icon from './Icon.svelte'
  import { t } from '../i18n/index.svelte'
  import { app, closeTool, moveTab, navigate } from '../stores/app.svelte'
  import { TOOL_META } from '../tools/registry'
  import type { ToolId } from '../types'

  /** The tool whose header this strip is in, left out of the strip. */
  let { current }: { current?: ToolId } = $props()

  let strip: HTMLDivElement | undefined = $state()

  /** The tool on screen has no tab of its own: its name is already on the display (2.8.7, author). */
  const shown = $derived(app.tabOrder.filter((id) => id !== current))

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
    void app.tabOrder.length
    edges()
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

  type Drag = { id: ToolId; el: HTMLElement; startX: number; grab: number; moved: boolean }
  let drag: Drag | null = null
  let dragId: ToolId | null = $state(null)
  let dragX = $state(0)
  /** A drag ends with a click on the tab under it; that click must not switch tabs. */
  let swallowClick = false

  function down(e: PointerEvent, id: ToolId): void {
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
    let before: ToolId | null = null
    for (const other of strip.querySelectorAll<HTMLElement>('.tab')) {
      if (other === d.el) continue
      const r = other.getBoundingClientRect()
      if (r.left + r.width / 2 >= centre) {
        before = other.dataset.tool as ToolId
        break
      }
    }
    moveTab(d.id, before)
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

  function pick(id: ToolId): void {
    if (swallowClick) return
    navigate({ name: 'tool', tool: id })
  }

  function auxClick(e: MouseEvent, id: ToolId): void {
    if (e.button !== 1) return
    e.preventDefault()
    void closeTool(id)
  }
</script>

<div
  class="tabs"
  class:dragging={dragId !== null}
  class:more-left={moreLeft}
  class:more-right={moreRight}
  bind:this={strip}
  role="tablist"
  aria-label={t('tabs.label')}
  onwheel={wheel}
  onscroll={edges}
>
  {#each shown as id (id)}
    <div
      class="tab well"
      data-tool={id}
      class:lifted={id === dragId}
      style:transform={id === dragId ? `translateX(${dragX}px)` : null}
      role="presentation"
      animate:slide={{ duration: id === dragId ? 0 : 120 }}
      onpointerdown={(e) => down(e, id)}
      onauxclick={(e) => auxClick(e, id)}
    >
      <button
        class="pick"
        role="tab"
        aria-selected="false"
        onmousedown={(e) => e.button === 1 && e.preventDefault()}
        onclick={() => pick(id)}
      >
        <span class="glyph"><Icon d={TOOL_META[id].icon} size={14} /></span>
        <span class="name">{t(`tool.${id}.name`)}</span>
      </button>
      <button class="close" aria-label={t('tabs.close')} title={t('tabs.close')} onclick={() => void closeTool(id)}>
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

  :global(:root[data-design='simple']) .glyph {
    color: var(--accent);
  }

  .name {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .tab:hover {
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
</style>

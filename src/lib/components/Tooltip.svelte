<!--
  One tooltip for the whole app, in the skin, instead of the grey native one.
  Components keep writing plain `title="…"`; while the pointer (or keyboard
  focus) is on such an element its title is parked in `data-tip` so the
  native tooltip never shows, and put back when it leaves, so Svelte's own
  bookkeeping of the attribute stays true. Mounted once in App.svelte.

  Timing like a real tooltip: a pause before the first one, then instant
  while the user sweeps across a toolbar; any press or key hides it.
-->
<script lang="ts">
  import { onMount, tick } from 'svelte'

  const SHOW_DELAY = 550
  /** After one closes, the next opens at once if it comes within this. */
  const WARM_WINDOW = 450
  const GAP = 6
  const MARGIN = 4
  const ID = 'mory-tooltip'

  let text = $state('')
  let shown = $state(false)
  let left = $state(0)
  let top = $state(0)
  let tip: HTMLDivElement | undefined = $state()

  let owner: HTMLElement | null = null
  let showTimer: ReturnType<typeof setTimeout> | undefined
  let lastHidden = 0
  /** A press on the owner silences it until the pointer leaves. */
  let silenced = false
  let watcher: MutationObserver | undefined

  function eligible(el: Element | null): HTMLElement | null {
    const found = el?.closest<HTMLElement>('[title], [data-tip]') ?? null
    if (!found || found.tagName === 'IFRAME') return null
    return found
  }

  function take(el: HTMLElement): void {
    const title = el.getAttribute('title')
    if (title === null) return
    el.dataset.tip = title
    el.removeAttribute('title')
    if (el === owner) text = title
  }

  function release(el: HTMLElement): void {
    const parked = el.dataset.tip
    if (parked !== undefined) {
      if (!el.hasAttribute('title')) el.setAttribute('title', parked)
      delete el.dataset.tip
    }
    unlinkDescription(el)
  }

  function linkDescription(el: HTMLElement): void {
    const ids = (el.getAttribute('aria-describedby') ?? '').split(/\s+/).filter(Boolean)
    if (!ids.includes(ID)) el.setAttribute('aria-describedby', [...ids, ID].join(' '))
  }

  function unlinkDescription(el: HTMLElement): void {
    const ids = (el.getAttribute('aria-describedby') ?? '').split(/\s+/).filter((x) => x && x !== ID)
    if (ids.length) el.setAttribute('aria-describedby', ids.join(' '))
    else el.removeAttribute('aria-describedby')
  }

  function hide(): void {
    clearTimeout(showTimer)
    if (shown) lastHidden = performance.now()
    shown = false
    if (owner) unlinkDescription(owner)
  }

  function leave(): void {
    hide()
    watcher?.disconnect()
    if (owner) release(owner)
    owner = null
    silenced = false
  }

  function enter(el: HTMLElement): void {
    if (el === owner) return
    leave()
    owner = el
    take(el)
    text = el.dataset.tip ?? ''
    if (!text.trim()) return
    // The component may change its title while it is hovered (a shortcut,
    // a file name): park the new one and show it.
    watcher = new MutationObserver(() => {
      if (owner && owner.hasAttribute('title')) take(owner)
    })
    watcher.observe(el, { attributes: true, attributeFilter: ['title'] })
    const warm = performance.now() - lastHidden < WARM_WINDOW
    clearTimeout(showTimer)
    showTimer = setTimeout(() => void show(), warm ? 0 : SHOW_DELAY)
  }

  async function show(): Promise<void> {
    if (!owner || silenced || !owner.isConnected || !text.trim()) return
    shown = true
    linkDescription(owner)
    await tick()
    place()
  }

  /** Below the element, centred; above when there is no room; kept on screen. */
  function place(): void {
    if (!owner || !tip) return
    const r = owner.getBoundingClientRect()
    const w = tip.offsetWidth
    const h = tip.offsetHeight
    let y = r.bottom + GAP
    if (y + h > window.innerHeight - MARGIN) y = Math.max(MARGIN, r.top - GAP - h)
    const x = Math.min(Math.max(MARGIN, r.left + r.width / 2 - w / 2), window.innerWidth - w - MARGIN)
    left = Math.round(x)
    top = Math.round(y)
  }

  onMount(() => {
    const onOver = (e: PointerEvent) => {
      if (e.pointerType === 'touch') return
      const el = eligible(e.target as Element)
      if (el) enter(el)
      else if (owner && !owner.contains(e.target as Node)) leave()
    }
    const onOut = (e: PointerEvent) => {
      if (!owner) return
      const to = e.relatedTarget as Node | null
      if (!to || !owner.contains(to)) {
        // Moving onto another titled element is handled by its pointerover.
        if (!eligible(to as Element | null)) leave()
      }
    }
    const onDown = () => {
      silenced = true
      hide()
    }
    const onFocusIn = (e: FocusEvent) => {
      const target = e.target as HTMLElement
      // Keyboard focus only: a click already shows what it pressed.
      if (!target.matches?.(':focus-visible')) return
      const el = eligible(target)
      if (el) enter(el)
    }
    const onFocusOut = (e: FocusEvent) => {
      if (!owner || !owner.contains(e.target as Node) || owner.contains(e.relatedTarget as Node)) return
      // A focused button removed by a re-render fires focusout in the middle
      // of Svelte's update, where changing state throws: leave just after it.
      const left = owner
      queueMicrotask(() => {
        if (owner === left) leave()
      })
    }
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape' || e.ctrlKey || e.altKey || e.metaKey) hide()
    }
    const onScroll = () => hide()

    document.addEventListener('pointerover', onOver, true)
    document.addEventListener('pointerout', onOut, true)
    document.addEventListener('pointerdown', onDown, true)
    document.addEventListener('focusin', onFocusIn)
    document.addEventListener('focusout', onFocusOut)
    document.addEventListener('keydown', onKey, true)
    document.addEventListener('wheel', onScroll, { capture: true, passive: true })
    window.addEventListener('blur', leave)
    return () => {
      leave()
      document.removeEventListener('pointerover', onOver, true)
      document.removeEventListener('pointerout', onOut, true)
      document.removeEventListener('pointerdown', onDown, true)
      document.removeEventListener('focusin', onFocusIn)
      document.removeEventListener('focusout', onFocusOut)
      document.removeEventListener('keydown', onKey, true)
      document.removeEventListener('wheel', onScroll, true)
      window.removeEventListener('blur', leave)
    }
  })
</script>

{#if shown}
  <div bind:this={tip} id={ID} class="tooltip" role="tooltip" style:left="{left}px" style:top="{top}px">{text}</div>
{/if}

<style>
  /* A strip of LCD on a steel lip: pale readout, hazard tick on the left. */
  .tooltip {
    position: fixed;
    z-index: 1000;
    max-width: 320px;
    padding: 4px 8px 4px 10px;
    background: var(--tx-well) 0 0 / 128px 128px var(--well-0);
    box-shadow:
      inset 0 0 0 1px var(--steel-0),
      inset 3px 0 0 var(--hazard),
      var(--shadow-2);
    color: var(--lcd-text);
    font-family: var(--font-ui);
    font-size: var(--fs-sm);
    line-height: 1.35;
    white-space: pre-line;
    overflow-wrap: anywhere;
    /* Appears at once, with no flicker-in, everywhere (author, 2026-11-05). */
    pointer-events: none;
  }
</style>

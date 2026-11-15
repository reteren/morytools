<!--
  A colour key: a swatch and a name on a button; a click opens the app's own
  picker (ColorField) on a small rusted plate under it, with a yellow Done.
  Replaces the native <input type="color"> (3.0.0, author: "why is there a
  plain colour palette here? use the designed one everywhere"); WebView2
  draws that one in Windows' own grey and ignores the theme.
-->
<script lang="ts">
  import { tick } from 'svelte'
  import { t } from '../i18n/index.svelte'
  import { rustStyle, seedOf } from '../rust'
  import ColorField from './ColorField.svelte'

  type Rgb = [number, number, number]

  let {
    value,
    onChange,
    label,
    disabled = false,
    showLabel = true,
    live = true,
  }: {
    /** "#rrggbb". */
    value: string
    /** Called on every change while the picker is open. */
    onChange: (hex: string) => void
    label: string
    disabled?: boolean
    /** False: the swatch alone, `label` only as its accessible name. */
    showLabel?: boolean
    /** False: `onChange` once, when the picker closes (a change that restarts work). */
    live?: boolean
  } = $props()

  let button: HTMLButtonElement
  let panel = $state<HTMLDivElement>()
  let open = $state(false)
  let place = $state<{ left: number; top: number } | null>(null)
  let rgb = $state<Rgb>([0, 0, 0])

  function toRgb(hex: string): Rgb {
    const m = /^#?([0-9a-f]{6})$/i.exec(hex.trim())
    const n = m ? parseInt(m[1]!, 16) : 0
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255]
  }

  function toHex([r, g, b]: Rgb): string {
    return `#${[r, g, b].map((v) => Math.max(0, Math.min(255, Math.round(v))).toString(16).padStart(2, '0')).join('')}`
  }

  // The picker's colour goes out as it changes; an outside change comes in.
  $effect(() => {
    const hex = toHex(rgb)
    if (open && live && hex !== value.toLowerCase()) onChange(hex)
  })

  function portal(node: HTMLElement): { destroy: () => void } {
    document.body.appendChild(node)
    return { destroy: () => node.remove() }
  }

  async function show(): Promise<void> {
    if (disabled) return
    rgb = toRgb(value)
    place = null
    open = true
    await tick()
    if (!panel) return
    // Under the key, kept inside the window; above it when there is no room below.
    const r = button.getBoundingClientRect()
    const w = panel.offsetWidth
    const h = panel.offsetHeight
    const left = Math.max(8, Math.min(r.left, window.innerWidth - w - 8))
    const below = r.bottom + 6
    const top = Math.max(8, Math.min(below + h <= window.innerHeight - 8 ? below : r.top - h - 6, window.innerHeight - h - 8))
    place = { left, top }
  }

  function close(refocus = true): void {
    if (!open) return
    open = false
    const hex = toHex(rgb)
    if (!live && hex !== value.toLowerCase()) onChange(hex)
    if (refocus) button?.focus()
  }
</script>

<svelte:window
  onpointerdown={(e) => {
    if (open && !panel?.contains(e.target as Node) && !button.contains(e.target as Node)) close(false)
  }}
  onkeydowncapture={(e) => {
    if (open && e.key === 'Escape') {
      e.preventDefault()
      e.stopPropagation()
      close()
    }
  }}
  onresize={() => close(false)}
/>

<button
  bind:this={button}
  type="button"
  class="btn small color-key"
  aria-label={showLabel ? undefined : label}
  aria-haspopup="dialog"
  aria-expanded={open}
  aria-pressed={open}
  {disabled}
  onclick={() => (open ? close() : void show())}
>
  <span class="swatch" style:background={value}></span>
  {#if showLabel}<span>{label}</span>{/if}
</button>

{#if open}
  <div
    bind:this={panel}
    use:portal
    class="color-pop plate rusted"
    role="dialog"
    aria-label={label}
    style={rustStyle(seedOf(`color-pop-${label}`))}
    style:left="{place?.left ?? 0}px"
    style:top="{place?.top ?? 0}px"
    style:visibility={place ? null : 'hidden'}
  >
    <span class="title stamp">{label}</span>
    <ColorField bind:color={rgb} squareHeight={120} />
    <button class="btn primary done" onclick={() => close()}>{t('color.done')}</button>
  </div>
{/if}

<style>
  .color-key {
    gap: 7px;
  }

  .swatch {
    width: 16px;
    height: 16px;
    flex: none;
    box-shadow: inset 0 0 0 1px rgb(0 0 0 / 0.55), 0 0 0 1px var(--steel-4);
  }

  /* A small rusted plate in an iron frame: a dark outer rim, a lit bevel,
     four rivets and rust creeping in from the edges. */
  .color-pop {
    position: fixed;
    z-index: 1000;
    display: flex;
    flex-direction: column;
    gap: 9px;
    width: 272px;
    padding: 14px 16px 16px;
    box-shadow:
      var(--raised),
      0 0 0 3px var(--steel-1),
      0 0 0 4px var(--steel-0),
      var(--shadow-3);
    animation: pop var(--dur-med) var(--ease-out);
  }

  .color-pop::before {
    content: '';
    position: absolute;
    inset: 4px;
    pointer-events: none;
    background:
      var(--tx-rivet) left top / var(--rivet) var(--rivet) no-repeat,
      var(--tx-rivet) right top / var(--rivet) var(--rivet) no-repeat,
      var(--tx-rivet) left bottom / var(--rivet) var(--rivet) no-repeat,
      var(--tx-rivet) right bottom / var(--rivet) var(--rivet) no-repeat;
  }

  .title {
    font-size: var(--fs-2xs);
    letter-spacing: 0.12em;
    text-transform: uppercase;
    padding-left: 6px;
  }

  .done {
    height: 30px;
  }

  @keyframes pop {
    from {
      clip-path: inset(0 0 100% 0);
    }
    to {
      clip-path: inset(0 0 0 0);
    }
  }

  :global(:root[data-design='simple']) .color-pop {
    background: var(--surface-2);
    box-shadow: 0 0 0 1px var(--border-2), var(--shadow-3);
  }

  :global(:root[data-design='simple']) .color-pop::before {
    content: none;
  }
</style>

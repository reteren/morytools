<script lang="ts" generics="V extends string">
  // A select in the app's own style: the native <select> list is drawn by
  // WebView2 and ignores the theme. Opens up when there is no room below.
  import { tick } from 'svelte'

  let {
    value,
    options,
    onChange,
    onPreview,
    label,
    disabled = false,
  }: {
    value: V
    /** `divider`: a thin line above the option, starting a group. */
    options: { value: V; label: string; divider?: boolean }[]
    onChange: (value: V) => void
    onPreview?: (value: V | null) => void
    /** Accessible name. */
    label: string
    disabled?: boolean
  } = $props()

  let button: HTMLButtonElement
  let list = $state<HTMLUListElement>()
  let open = $state(false)
  let highlighted = $state(0)
  let openedValue: V
  let place = $state<{ left: number; top: number | null; bottom: number | null; minWidth: number; maxHeight: number }>({
    left: 0,
    top: 0,
    bottom: null,
    minWidth: 0,
    maxHeight: 0,
  })

  const current = $derived(options.find((o) => o.value === value))

  // The open list lives on <body> (author, mory3: inside a dialog it was cut
  // off by the frame, drawn under it and could not be clicked): no dialog's
  // overflow, transform or stacking order can reach it there.
  function portal(node: HTMLElement): { destroy: () => void } {
    document.body.appendChild(node)
    return { destroy: () => node.remove() }
  }

  async function show(): Promise<void> {
    if (disabled || open) return
    const rect = button.getBoundingClientRect()
    const below = window.innerHeight - rect.bottom
    // Rows are 28 px; plus padding.
    const needed = options.length * 28 + 12
    // A list taller than the room it gets scrolls.
    place =
      below >= needed || below >= rect.top
        ? { left: rect.left, top: rect.bottom + 4, bottom: null, minWidth: rect.width, maxHeight: below - 12 }
        : { left: rect.left, top: null, bottom: window.innerHeight - rect.top + 4, minWidth: rect.width, maxHeight: rect.top - 12 }
    highlighted = Math.max(0, options.findIndex((o) => o.value === value))
    openedValue = value
    open = true
    onPreview?.(options[highlighted]?.value ?? null)
    await tick()
    list?.focus()
    list?.children[highlighted]?.scrollIntoView({ block: 'nearest' })
  }

  function close(refocus = true, picked = false): void {
    open = false
    if (!picked) onPreview?.(null)
    if (refocus) button.focus()
  }

  function pick(index: number): void {
    const option = options[index]
    close(true, true)
    onPreview?.(null)
    if (option && option.value !== openedValue) onChange(option.value)
  }

  function onButtonKey(e: KeyboardEvent): void {
    if (['ArrowDown', 'ArrowUp', 'Enter', ' '].includes(e.key)) {
      e.preventDefault()
      e.stopPropagation()
      void show()
    }
  }

  function onListKey(e: KeyboardEvent): void {
    const last = options.length - 1
    const previous = highlighted
    if (e.key === 'ArrowDown') highlighted = Math.min(last, highlighted + 1)
    else if (e.key === 'ArrowUp') highlighted = Math.max(0, highlighted - 1)
    else if (e.key === 'Home') highlighted = 0
    else if (e.key === 'End') highlighted = last
    else if (e.key === 'Enter' || e.key === ' ') pick(highlighted)
    else if (e.key === 'Escape' || e.key === 'Tab') close(e.key === 'Escape')
    else return
    if (highlighted !== previous) {
      onPreview?.(options[highlighted]?.value ?? null)
      list?.children[highlighted]?.scrollIntoView({ block: 'nearest' })
    }
    // Keep Esc / Space / arrows away from the page shortcuts and the timeline.
    if (e.key !== 'Tab') e.preventDefault()
    e.stopPropagation()
  }
</script>

<svelte:window
  onpointerdown={(e) => {
    if (open && !list?.contains(e.target as Node) && !button.contains(e.target as Node)) close(false)
  }}
  onresize={() => open && close(false)}
/>

<button
  bind:this={button}
  type="button"
  class="trigger"
  class:open
  aria-haspopup="listbox"
  aria-expanded={open}
  aria-label={label}
  {disabled}
  onclick={() => (open ? close() : void show())}
  onkeydown={onButtonKey}
>
  <span class="value">{current?.label ?? ''}</span>
  <span class="chevron" aria-hidden="true"></span>
</button>

{#if open}
  <ul
    bind:this={list}
    use:portal
    class="menu"
    class:up={place.bottom !== null}
    role="listbox"
    tabindex="-1"
    aria-label={label}
    style:left="{place.left}px"
    style:top={place.top === null ? null : `${place.top}px`}
    style:bottom={place.bottom === null ? null : `${place.bottom}px`}
    style:min-width="{place.minWidth}px"
    style:max-height="{place.maxHeight}px"
    onkeydown={onListKey}
  >
    {#each options as option, i (option.value)}
      <li
        role="option"
        aria-selected={option.value === value}
        class:selected={option.value === value}
        class:highlighted={i === highlighted}
        class:divider={option.divider && i > 0}
        onpointerenter={() => {
          highlighted = i
          onPreview?.(option.value)
        }}
        onclick={() => pick(i)}
        onkeydown={() => {}}
      >
        {option.label}
      </li>
    {/each}
  </ul>
{/if}

<style>
  .trigger {
    display: inline-flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    height: 26px;
    min-width: 76px;
    padding: 0 6px 0 8px;
    border: 0;
    background: var(--well-0);
    box-shadow: var(--sunken);
    color: var(--lcd-text);
    cursor: pointer;
  }

  .trigger:hover:not(:disabled) {
    background: var(--well-1);
  }

  .trigger.open {
    box-shadow: var(--sunken), inset 0 0 0 1px var(--hazard);
  }

  .trigger:disabled {
    opacity: 0.45;
    cursor: default;
  }

  /* One line: a long choice is cut with an ellipsis, not wrapped out of the key. */
  .value {
    min-width: 0;
    overflow: hidden;
    text-align: start;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }

  /* A small steel key with a pressed arrow, like a skin's drop button. */
  .chevron {
    width: 14px;
    height: 16px;
    flex: none;
    background: var(--tx-plate) 0 0 / 256px 256px var(--steel-3);
    -webkit-mask: none;
    mask: none;
    box-shadow: var(--raised-soft), inset 0 0 0 1px var(--steel-0);
    position: relative;
  }
  .chevron::after {
    content: '';
    position: absolute;
    inset: 0;
    background: var(--ink-plate);
    -webkit-mask: var(--chevron-mask) center / 8px 5px no-repeat;
    mask: var(--chevron-mask) center / 8px 5px no-repeat;
  }

  .trigger.open .chevron {
    box-shadow: var(--pressed);
  }

  .menu {
    position: fixed;
    z-index: 1000;
    margin: 0;
    padding: 3px;
    list-style: none;
    border: 0;
    background: var(--tx-well) 0 0 / 128px 128px var(--well-0);
    box-shadow: inset 0 0 0 1px var(--steel-0), inset 1px 1px 0 1px var(--well-2), var(--shadow-3);
    color: var(--lcd-text);
    outline: none;
    overflow-y: auto;
    animation: shutter var(--dur-med) var(--ease-out);
  }

  li {
    display: flex;
    align-items: center;
    height: 22px;
    padding: 0 10px;
    font-size: var(--fs-sm);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    cursor: pointer;
  }

  /* A group starts under a thin groove, as in Photoshop's blend list. */
  li.divider {
    margin-top: 7px;
    position: relative;
  }
  li.divider::before {
    content: '';
    position: absolute;
    left: 4px;
    right: 4px;
    top: -4px;
    height: 1px;
    background: var(--steel-0);
    box-shadow: 0 1px 0 var(--well-2);
  }

  li.highlighted {
    background: var(--well-3);
    color: var(--text-bright);
  }

  li.selected {
    color: var(--hazard);
    font-weight: 700;
    box-shadow: inset 3px 0 0 var(--hazard);
  }

  /* A shutter rolls down from the field (up, when the list opens above it).
     A clip, not a scale: the text never stretches. */
  @keyframes shutter {
    from {
      clip-path: inset(0 0 100% 0);
    }
    to {
      clip-path: inset(0 0 0 0);
    }
  }

  @keyframes shutter-up {
    from {
      clip-path: inset(100% 0 0 0);
    }
    to {
      clip-path: inset(0 0 0 0);
    }
  }

  .menu.up {
    animation-name: shutter-up;
  }

  @media (prefers-reduced-motion: reduce) {
    .menu {
      animation: none;
    }
  }
</style>

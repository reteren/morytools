<script lang="ts" generics="V extends string">
  // A select in the app's own style: the native <select> list is drawn by
  // WebView2 and ignores the theme. Opens up when there is no room below.
  import { tick } from 'svelte'

  let {
    value,
    options,
    onChange,
    label,
    disabled = false,
  }: {
    value: V
    options: { value: V; label: string }[]
    onChange: (value: V) => void
    /** Accessible name. */
    label: string
    disabled?: boolean
  } = $props()

  let button: HTMLButtonElement
  let list = $state<HTMLUListElement>()
  let open = $state(false)
  let highlighted = $state(0)
  let place = $state<{ left: number; top: number | null; bottom: number | null; minWidth: number }>({
    left: 0,
    top: 0,
    bottom: null,
    minWidth: 0,
  })

  const current = $derived(options.find((o) => o.value === value))

  async function show(): Promise<void> {
    if (disabled || open) return
    const rect = button.getBoundingClientRect()
    const below = window.innerHeight - rect.bottom
    // Rows are 28 px; plus padding.
    const needed = options.length * 28 + 12
    place =
      below >= needed || below >= rect.top
        ? { left: rect.left, top: rect.bottom + 4, bottom: null, minWidth: rect.width }
        : { left: rect.left, top: null, bottom: window.innerHeight - rect.top + 4, minWidth: rect.width }
    highlighted = Math.max(0, options.findIndex((o) => o.value === value))
    open = true
    await tick()
    list?.focus()
  }

  function close(refocus = true): void {
    open = false
    if (refocus) button.focus()
  }

  function pick(index: number): void {
    const option = options[index]
    close()
    if (option && option.value !== value) onChange(option.value)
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
    if (e.key === 'ArrowDown') highlighted = Math.min(last, highlighted + 1)
    else if (e.key === 'ArrowUp') highlighted = Math.max(0, highlighted - 1)
    else if (e.key === 'Home') highlighted = 0
    else if (e.key === 'End') highlighted = last
    else if (e.key === 'Enter' || e.key === ' ') pick(highlighted)
    else if (e.key === 'Escape' || e.key === 'Tab') close(e.key === 'Escape')
    else return
    // Keep Esc / Space / arrows away from the page shortcuts and the timeline.
    e.preventDefault()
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
    class="menu"
    role="listbox"
    tabindex="-1"
    aria-label={label}
    style:left="{place.left}px"
    style:top={place.top === null ? null : `${place.top}px`}
    style:bottom={place.bottom === null ? null : `${place.bottom}px`}
    style:min-width="{place.minWidth}px"
    onkeydown={onListKey}
  >
    {#each options as option, i (option.value)}
      <li
        role="option"
        aria-selected={option.value === value}
        class:selected={option.value === value}
        class:highlighted={i === highlighted}
        onpointerenter={() => (highlighted = i)}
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
    height: 32px;
    min-width: 76px;
    padding: 0 10px 0 12px;
    border: 1px solid var(--border-2);
    border-radius: var(--r-sm);
    background: var(--input-bg);
    color: var(--text-1);
    cursor: pointer;
    transition: border-color var(--dur-fast) var(--ease-out), background var(--dur-fast) var(--ease-out);
  }

  .trigger:hover:not(:disabled) {
    border-color: var(--border-3);
    background: var(--surface-3);
  }

  .trigger.open {
    border-color: var(--accent);
  }

  .trigger:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .value {
    font-variant-numeric: tabular-nums;
  }

  .chevron {
    width: 10px;
    height: 6px;
    background: var(--text-2);
    mask: var(--chevron-mask) center / contain no-repeat;
    transition: transform var(--dur-fast) var(--ease-out);
  }

  .trigger.open .chevron {
    transform: rotate(180deg);
  }

  .menu {
    position: fixed;
    z-index: 50;
    margin: 0;
    padding: 4px;
    list-style: none;
    border: 1px solid var(--border-2);
    border-radius: var(--r-md);
    background: var(--surface-2);
    box-shadow: var(--shadow-2);
    outline: none;
    animation: appear var(--dur-fast) var(--ease-out);
  }

  li {
    display: flex;
    align-items: center;
    height: 28px;
    padding: 0 10px;
    border-radius: var(--r-xs);
    font-size: var(--fs-sm);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    cursor: pointer;
  }

  li.highlighted {
    background: var(--overlay-1);
  }

  li.selected {
    color: var(--accent);
    font-weight: 600;
  }

  @keyframes appear {
    from {
      opacity: 0;
      transform: translateY(-2px);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .menu {
      animation: none;
    }
  }
</style>

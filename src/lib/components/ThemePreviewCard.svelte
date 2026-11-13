<!--
  A theme drawn as a tiny morytools home screen in its own five colours:
  title bar, header with the tab bay, a grid of tool cards (one lit by the
  accent), all on the window background. After hive's ThemePreviewCard
  (github.com/reteren/hive, same author).
-->
<script lang="ts">
  import { deriveThemeTokens, type ThemeColors } from '../theme/colors'

  let {
    name,
    colors,
    active,
    label,
    badge,
    onclick,
  }: { name: string; colors: ThemeColors; active: boolean; label: string; badge?: string; onclick: () => void } = $props()

  const tokens = $derived(deriveThemeTokens(colors))
</script>

<button
  class="card"
  class:active
  type="button"
  aria-label={label}
  aria-pressed={active}
  style:--p-board={colors.board}
  style:--p-base={colors.base}
  style:--p-raised={tokens['--surface-4']}
  style:--p-work={colors.work}
  style:--p-accent={colors.accent}
  style:--p-text={colors.text}
  style:--p-dim={tokens['--text-3']}
  style:--p-border={tokens['--border-1']}
  {onclick}
>
  <span class="preview" aria-hidden="true">
    <span class="bar"><span class="line short"></span></span>
    <span class="head">
      <span class="line brand"></span>
      <span class="bay"></span>
    </span>
    <span class="grid">
      {#each [0, 1, 2, 3, 4, 5] as i (i)}
        <span class="tile" class:lit={i === 1}>
          <span class="glyph"></span>
          <span class="line"></span>
          <span class="line short dim"></span>
        </span>
      {/each}
    </span>
  </span>
  <span class="footer">
    <span class="name">{name}</span>
    {#if badge}<span class="badge">{badge}</span>{/if}
    <span class="dots" aria-hidden="true">
      <span style:background={colors.base}></span>
      <span style:background={colors.accent}></span>
      <span style:background={colors.text}></span>
      <span style:background={colors.board}></span>
      <span style:background={colors.work}></span>
    </span>
  </span>
</button>

<style>
  .card {
    display: grid;
    width: 100%;
    padding: 0;
    overflow: hidden;
    border: 0;
    border-radius: var(--r-md);
    background: var(--surface-2);
    box-shadow: inset 0 0 0 1px var(--border-2);
    color: var(--text-1);
    font: inherit;
    text-align: start;
    cursor: pointer;
  }

  .card:hover {
    box-shadow: inset 0 0 0 1px var(--border-3);
  }

  .card.active {
    box-shadow: inset 0 0 0 2px var(--accent);
  }

  .preview {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin: 2px 2px 0;
    padding: 0 6px 6px;
    aspect-ratio: 16 / 10;
    border-radius: calc(var(--r-md) - 2px) calc(var(--r-md) - 2px) 0 0;
    background: var(--p-board);
  }

  .bar {
    display: flex;
    align-items: center;
    height: 8px;
  }

  .head {
    display: flex;
    align-items: center;
    gap: 5px;
    height: 14px;
    padding: 0 5px;
    border-radius: 3px;
    background: var(--p-base);
    box-shadow: 0 0 0 1px var(--p-border);
  }

  .bay {
    flex: 1;
    height: 7px;
    border-radius: 2px;
    background: var(--p-raised);
  }

  .grid {
    display: grid;
    flex: 1;
    grid-template-columns: repeat(3, 1fr);
    gap: 4px;
    padding-top: 2px;
  }

  .tile {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 3px;
    border-radius: 3px;
    background: var(--p-base);
    box-shadow: 0 0 0 1px var(--p-border);
  }

  .tile.lit {
    box-shadow: 0 0 0 1px var(--p-accent);
  }

  .glyph {
    width: 8px;
    height: 8px;
    border-radius: 2px;
    background: var(--p-work);
    box-shadow: inset 0 0 0 2px var(--p-work), inset 0 0 0 8px var(--p-text);
    opacity: 0.85;
  }

  .tile.lit .glyph {
    box-shadow: inset 0 0 0 2px var(--p-work), inset 0 0 0 8px var(--p-accent);
  }

  .line {
    display: block;
    width: 80%;
    height: 2px;
    border-radius: 1px;
    background: var(--p-text);
  }

  .line.short {
    width: 45%;
  }

  .line.brand {
    width: 18%;
  }

  .line.dim,
  .bar .line {
    background: var(--p-dim);
  }

  .footer {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    padding: 6px 8px 7px;
  }

  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    font-size: var(--fs-sm);
  }

  .badge {
    flex: none;
    font-size: var(--fs-2xs);
    color: var(--text-3);
  }

  .dots {
    display: flex;
    flex: none;
  }

  .dots span {
    width: 9px;
    height: 9px;
    margin-inline-start: -2px;
    border-radius: 50%;
    box-shadow: 0 0 0 1px var(--surface-2);
  }
</style>

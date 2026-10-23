<!--
  The tool grid (answer 18: grid first, iloveimg-style). Files dropped here
  light up the tools that accept them; clicking a card opens it with them.
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import ToolCard from '../lib/components/ToolCard.svelte'
  import { t } from '../lib/i18n/index.svelte'
  import { app, onFiles, openTool, toolInfo } from '../lib/stores/app.svelte'
  import { TOOL_ORDER, accepts } from '../lib/tools/registry'
  import type { ToolId } from '../lib/types'

  onMount(() => onFiles((files) => (app.pending = [...app.pending, ...files])))

  const kinds = $derived(new Set(app.pending.map((f) => f.kind)))

  function fits(id: ToolId): boolean {
    for (const k of kinds) if (!accepts(id, k)) return false
    return true
  }

  function open(id: ToolId): void {
    const files = app.pending.filter((f) => accepts(id, f.kind))
    openTool(id, files)
  }
</script>

<section class="home">
  <header>
    <h1>{t('app.name')}</h1>
    <p class="muted">{t('app.tagline')}</p>
  </header>

  {#if app.pending.length > 0}
    <div class="pending">
      <span>{t('home.pending', { count: app.pending.length })}</span>
      <button class="btn ghost" onclick={() => (app.pending = [])}>{t('home.pendingClear')}</button>
    </div>
  {/if}

  <div class="grid">
    {#each TOOL_ORDER as id (id)}
      <ToolCard
        {id}
        info={toolInfo(id)}
        highlighted={app.pending.length > 0 && fits(id)}
        dimmed={app.pending.length > 0 && !fits(id)}
        onopen={open}
      />
    {/each}
  </div>

  <p class="hint muted">{t('home.dropHint')}</p>
</section>

<style>
  .home {
    height: 100%;
    overflow: auto;
    padding: 28px 32px 40px;
  }

  header h1 {
    margin: 0;
    font-size: 26px;
    letter-spacing: -0.01em;
  }

  header p {
    margin: 4px 0 22px;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
    gap: 14px;
  }

  .pending {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 14px;
    padding: 8px 8px 8px 14px;
    border: 1px solid var(--accent);
    border-radius: var(--r-md);
    background: var(--accent-soft);
  }

  .hint {
    margin-top: 22px;
    font-size: var(--fs-sm);
    text-align: center;
  }
</style>

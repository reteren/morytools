<!--
  The progress window of an Explorer quick action (2.3.4; src-tauri/src/quick_window.rs).
  A small plate in a frame of girders: the title girder with the action on
  it, and in the middle the slot the saw rides along as the batch fills.
  The batch is polled (`quick_snapshot`), so nothing is missed while this
  page loads; Rust closes the window a moment after the batch ends.
-->
<script lang="ts">
  import { onMount } from 'svelte'

  import JobProgress from '../lib/components/JobProgress.svelte'
  import { setLanguage, setSystemLanguages, t } from '../lib/i18n/index.svelte'
  import * as ipc from '../lib/ipc'
  import { rustStyle, seedOf } from '../lib/rust'
  import type { QuickSnapshot } from '../lib/types'

  let snap = $state<QuickSnapshot | null>(null)

  onMount(() => {
    let alive = true
    // The window speaks the interface language, like the title Rust gives it.
    void Promise.all([ipc.getSettings(), ipc.getSystemLanguages().catch(() => [])])
      .then(([settings, tags]) => {
        setSystemLanguages(tags)
        setLanguage(settings.general.language)
      })
      .catch(() => {})
    const poll = async () => {
      while (alive) {
        try {
          snap = await ipc.quickSnapshot()
        } catch {
          // The window is going away.
        }
        await new Promise((r) => setTimeout(r, 120))
      }
    }
    void poll()
    return () => {
      alive = false
    }
  })
</script>

<div class="quick">
  <header class="girder" data-tauri-drag-region>
    <span class="rv" aria-hidden="true"></span>
    <span class="name" data-tauri-drag-region>morytools</span>
    <span class="rv" aria-hidden="true"></span>
    <span class="action" data-tauri-drag-region>{snap?.title ?? ''}</span>
    <span class="rv end" aria-hidden="true"></span>
  </header>
  <div class="frame">
    <div class="beam-v" aria-hidden="true"></div>
    <main class="plate rusted" style={rustStyle(seedOf('quick'))}>
      {#if snap}
        <p class="count">
          <span class="led on" class:hot={!snap.finished} aria-hidden="true"></span>
          {#if snap.finished}
            {t('quick.done')} · {snap.summary}
          {:else}
            {t('quick.count', { done: snap.done, total: snap.total })}
            {#if snap.failed > 0}· {t('quick.failed', { n: snap.failed })}{/if}
          {/if}
        </p>
        <JobProgress
          fileName={snap.current}
          fraction={snap.fraction}
          cancelling={snap.cancelling || snap.finished}
          onCancel={() => void ipc.quickCancel()}
        />
      {/if}
    </main>
    <div class="beam-v" aria-hidden="true"></div>
  </div>
  <div class="beam-h" aria-hidden="true"></div>
</div>

<style>
  .quick {
    display: flex;
    flex-direction: column;
    height: 100vh;
    overflow: hidden;
    background: var(--steel-1);
  }

  /* The title girder, as on the main window (TitleBar.svelte). */
  .girder {
    flex: none;
    display: flex;
    align-items: center;
    gap: 8px;
    height: 28px;
    padding: 0 8px 2px;
    background: var(--tx-frame-top) 0 0 / 384px 28px repeat-x var(--steel-3);
    user-select: none;
  }

  .rv {
    flex: none;
    width: var(--rivet);
    height: var(--rivet);
    background: var(--tx-rivet) 0 0 / 100% 100%;
    pointer-events: none;
  }

  .rv.end {
    margin-inline-start: auto;
  }

  .name,
  .action {
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.18em;
    text-transform: uppercase;
    color: var(--ink-plate);
    text-shadow: 0 1px 0 var(--ink-emboss);
    white-space: nowrap;
  }

  .action {
    overflow: hidden;
    text-overflow: ellipsis;
    letter-spacing: 0.08em;
  }

  .frame {
    flex: 1;
    display: flex;
    min-height: 0;
  }

  .frame > .beam-v {
    width: 10px;
  }

  main {
    flex: 1;
    display: grid;
    align-content: center;
    gap: 6px;
    padding: 10px 16px 8px 26px; /* room for the saw at 0 % */
    box-shadow: none;
  }

  .count {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0;
    font-size: var(--fs-sm);
    font-weight: 700;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>

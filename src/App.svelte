<!--
  Root: loads tools and settings, routes between Home / Tool / Settings, and
  owns the app-wide intake: drag & drop anywhere, Ctrl+V, Ctrl+O, and launch
  requests from Explorer (docs/UX.md, "Ввод файлов").
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { getCurrentWebview } from '@tauri-apps/api/webview'
  import { getCurrentWindow } from '@tauri-apps/api/window'
  import { revealItemInDir } from '@tauri-apps/plugin-opener'

  import { errorText, setSystemLanguages, t } from './lib/i18n/index.svelte'
  import * as ipc from './lib/ipc'
  import { actionFor, isEditable } from './lib/keys'
  import { installRangeWheel } from './lib/rangeWheel'
  import { preloadTools } from './lib/tools/loaders'
  import {
    app,
    applyAppearance,
    closeTool,
    cycleTool,
    deliverPaths,
    navigate,
    openFilesDialog,
    openTool,
    screenKey,
    toast,
  } from './lib/stores/app.svelte'
  import { checkOnStart, updates } from './lib/stores/updates.svelte'
  import type { LaunchRequest } from './lib/types'
  import TitleBar from './lib/components/TitleBar.svelte'
  import ScrollSparks from './lib/components/ScrollSparks.svelte'
  import Tooltip from './lib/components/Tooltip.svelte'
  import WindowEdges from './lib/components/WindowEdges.svelte'
  import Home from './routes/Home.svelte'
  import Settings from './routes/Settings.svelte'
  import ConfirmDialog from './lib/components/ConfirmDialog.svelte'
  import UpdateWindow from './lib/components/UpdateWindow.svelte'
  import ToolPage from './routes/ToolPage.svelte'

  let dragging = $state(false)
  /** A page reached from the keyboard (Esc, Ctrl+,) appears without the swap: keys repeat, motion would lag them. */
  let keyNav = $state(false)
  const routeKey = $derived(app.route.name === 'tool' ? `tool:${app.route.tool}` : app.route.name)
  /** Where the mouse last was: Ctrl+V lands there, like a drop. */
  let pointer: { x: number; y: number } | undefined

  async function handleLaunch(req: LaunchRequest): Promise<void> {
    // Quick actions never get here: Rust runs them headless (quick.rs).
    if (req.tool) {
      const files = req.files.length ? await ipc.probeFiles(req.files) : []
      openTool(req.tool, files)
    } else if (req.action === 'home') {
      // Explorer's "Open in morytools" (3.0.6): Home with these files waiting, the tool is picked there.
      app.pending = req.files.length ? await ipc.probeFiles(req.files) : []
      navigate({ name: 'home' })
    } else {
      await deliverPaths(req.files, 'sent')
    }
  }

  // A tool left for another screen stays alive (D-053) but falls silent.
  $effect(() => {
    void app.route
    for (const media of document.querySelectorAll<HTMLMediaElement>('.tool-slot[hidden] video, .tool-slot[hidden] audio')) {
      if (!media.paused) media.pause()
    }
  })

  onMount(() => {
    preloadTools()
    const cleanups: Array<() => void> = []
    let disposed = false
    const addCleanup = (cleanup: () => void) => {
      if (disposed) cleanup()
      else cleanups.push(cleanup)
    }
    addCleanup(installRangeWheel())

    ;(async () => {
      try {
        const [tools, settings, systemLanguages] = await Promise.all([
          ipc.listTools(),
          ipc.getSettings(),
          ipc.getSystemLanguages().catch(() => []),
        ])
        if (disposed) return
        app.tools = tools
        app.settings = settings
        setSystemLanguages(systemLanguages)
        applyAppearance(settings)
        const initial = await ipc.takeInitialLaunch()
        for (const req of initial) {
          if (disposed) return
          await handleLaunch(req)
        }
        if (await ipc.selfTestWindow()) {
          const { frontendProbe } = await import('./lib/selftest')
          await ipc.runSelfTest(ipc.newJobId('self-test'), await frontendProbe())
          return
        }
        void checkOnStart()
      } catch (e) {
        if (!disposed) toast(errorText(ipc.asMoryError(e)))
      }

      if (disposed) return
      const unLaunch = await ipc.onLaunchRequest((req) => {
        if (!disposed) void handleLaunch(req)
      })
      addCleanup(unLaunch)

      if (disposed) return
      const unMenu = await ipc.onMenuAction((action) => {
        if (!disposed && action === 'settings') navigate({ name: 'settings' })
      })
      addCleanup(unMenu)

      if (disposed) return
      const unDrop = await getCurrentWebview().onDragDropEvent((event) => {
        if (disposed) return
        const p = event.payload
        // The update window covers whatever would take the files.
        if (updates.open && p.type !== 'leave') return
        // Physical pixels; a tool may care where the files are.
        const dpr = window.devicePixelRatio || 1
        if (p.type === 'enter' || p.type === 'over') {
          dragging = true
          app.dragAt = { x: p.position.x / dpr, y: p.position.y / dpr }
        } else if (p.type === 'leave') {
          dragging = false
          app.dragAt = null
        } else if (p.type === 'drop') {
          dragging = false
          app.dragAt = null
          void deliverPaths(p.paths, 'drop', { x: p.position.x / dpr, y: p.position.y / dpr })
        }
      })
      addCleanup(unDrop)
    })()

    return () => {
      disposed = true
      cleanups.forEach((fn) => fn())
    }
  })

  async function paste(): Promise<void> {
    try {
      const paths = await ipc.pasteFromClipboard()
      if (paths.length === 0) toast(t('files.pasteEmpty'))
      else await deliverPaths(paths, 'paste', pointer)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  function onKey(e: KeyboardEvent): void {
    // Ctrl+R / Ctrl+Shift+R / F5 would reload the webview and drop unsaved work
    // (author, 2026-11-05). WebView2 skips its reload when the page cancels the key.
    if ((e.code === 'KeyR' && (e.ctrlKey || e.metaKey)) || e.key === 'F5') {
      e.preventDefault()
      return
    }
    // F11: full screen, as in a browser (D-058). Works from any screen and field.
    if (e.key === 'F11' && !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) {
      e.preventDefault()
      const win = getCurrentWindow()
      void win.isFullscreen().then((on) => win.setFullscreen(!on))
      return
    }
    // Tabs (D-070): from any screen and field, as in a browser.
    const action = actionFor(e)
    if (action === 'nextTab' || action === 'prevTab' || action === 'closeTab') {
      e.preventDefault()
      keyNav = true
      if (action === 'closeTab') {
        if (app.route.name === 'tool') void closeTool(app.route.tool)
      } else cycleTool(action === 'nextTab' ? 1 : -1)
      return
    }
    if (isEditable(e.target)) return
    switch (action) {
      case 'open':
        // The Editor opens its own file on Ctrl+O; both answering showed two dialogs.
        if (e.defaultPrevented) return
        void openFilesDialog()
        break
      case 'paste':
        void paste()
        break
      case 'settings':
        keyNav = true
        navigate({ name: 'settings' })
        break
      case 'back':
        // A tool that used Esc itself (closed a menu, dropped a selection) keeps the screen.
        if (e.defaultPrevented) return
        keyNav = true
        if (app.route.name !== 'home') navigate({ name: 'home' })
        break
      default:
        return
    }
    e.preventDefault()
  }
</script>

<svelte:window
  onkeydown={onKey}
  onpointerdown={() => (keyNav = false)}
  onpointermove={(e) => (pointer = { x: e.clientX, y: e.clientY })}
  onpointerleave={() => (pointer = undefined)}
/>

<div class="shell">
  <TitleBar />

  <div class="framed">
  <div class="beam-v frame" aria-hidden="true"></div>
  <div class="page">
    {#key routeKey}
      {#if app.route.name !== 'tool'}
        <div class="swap" class:instant={keyNav}>
          {#if app.route.name === 'home'}
            <Home />
          {:else}
            <Settings />
          {/if}
        </div>
      {/if}
    {/key}
    <!-- Every tool opened since start stays here, hidden when another screen
         is up (D-053): coming back finds it as it was. A hidden slot is
         display: none, so the plate-drop plays again when it shows. -->
    {#each app.openTools as id (id)}
      <!-- Tab to tab: the tool is just there, no plate drop (2.8.7, author: "remove the shake"). -->
      <div
        class="swap tool-slot"
        class:instant={keyNav || app.from.name === 'tool'}
        hidden={!(app.route.name === 'tool' && app.route.tool === id)}
        inert={!(app.route.name === 'tool' && app.route.tool === id)}
      >
        <ToolPage tool={id} />
      </div>
    {/each}
  </div>
  <div class="beam-v frame right" aria-hidden="true"></div>
  </div>
  <div class="beam-h frame" aria-hidden="true"></div>

  {#if dragging && app.ownDropVeil !== screenKey()}
    <div class="drop-veil" aria-hidden="true"></div>
  {/if}

  {#if app.toast}
    <!-- Above every panel and girder of the window (2.9.2, author). -->
    <div class="toast" role="status">
      <span>{app.toast}</span>
      {#if app.toastPath}
        {@const path = app.toastPath}
        <button class="btn primary" onclick={() => revealItemInDir(path).catch(() => toast(t('error.revealFile')))}>{t('toast.openFolder')}</button>
      {/if}
    </div>
  {/if}

  <UpdateWindow />
  <ConfirmDialog />
  <Tooltip />
  <ScrollSparks />
  <WindowEdges />
</div>

<style>
  .shell {
    position: relative;
    display: flex;
    flex-direction: column;
    height: 100%;
  }

  /* The window sits in a frame of girders: the top one is the title bar
     (TitleBar.svelte, 2.0.9), the others are 8-texel girders (2.0.7). */
  .framed {
    display: flex;
    flex: 1;
    min-height: 0;
  }

  /* The frame below the title bar is one picture (2.2.4): one round iron tube
     down the left, round the bottom and up the right, so its sheen, tint and
     rust run on through the joints. Since the window resizes (2.3.9, D-058)
     the tube is drawn for a 5K window (tools/gen_textures.py frame_whole,
     FRAME_MAX_WINDOW: 2560 × 1426 texels, 2 px each) and every girder shows
     its part counted from the bottom corners, so the bends stay in the
     corners at any size and nothing is stretched. The bottom girder's right
     end is the picture's own bottom-right bend, blended into the rest. */
  .beam-v.frame,
  .beam-h.frame {
    background: var(--tx-frame) left bottom / 5120px 2852px no-repeat, var(--steel-2);
  }

  .beam-v.frame {
    width: var(--frame);
    /* The picture's bottom edge is the bottom girder's, one girder lower. */
    background-position: left bottom calc(-1 * var(--frame));
  }

  .beam-v.frame.right {
    background-position: right bottom calc(-1 * var(--frame));
  }

  .beam-h.frame {
    position: relative;
    height: var(--frame);
    background-position: left bottom;
  }

  .beam-h.frame::after {
    content: '';
    position: absolute;
    inset: 0 0 0 auto;
    width: 360px;
    background: var(--tx-frame) right bottom / 5120px 2852px no-repeat;
    /* A long soft seam: the two stretches of tube share light and tone, only
       their rust and grain differ. */
    mask-image: linear-gradient(to right, transparent, #000 220px);
  }

  .page {
    position: relative;
    flex: 1;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
  }

  /* Plate swap: the old page is gone at once, the new one drops into its
     slot from just above and clunks home. No fade: a plate is either there
     or it is not. No fill mode, so no transform stays behind to trap
     position: fixed menus once it has landed. */
  .swap {
    height: 100%;
    animation: plate-drop 180ms var(--ease-clunk);
  }

  .swap.instant {
    animation: none;
  }

  .tool-slot[hidden] {
    display: none;
  }

  @keyframes plate-drop {
    from {
      transform: translateY(-10px);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .swap {
      animation: none;
    }
  }

  /* A loading bay: hazard stripes frame the window while files hover over it. */
  .drop-veil {
    position: absolute;
    inset: 6px;
    border: 10px solid transparent;
    border-image: var(--tx-hazard) 8 / 10px repeat;
    background: color-mix(in srgb, var(--hazard) 8%, transparent);
    box-shadow: inset 0 0 0 1px var(--hazard-ink);
    pointer-events: none;
    animation: bay var(--dur-med) var(--ease-clunk);
  }

  @keyframes bay {
    from {
      opacity: 0;
      inset: 14px;
    }
  }

  .toast {
    position: absolute;
    z-index: 999;
    display: flex;
    align-items: center;
    gap: 12px;
    left: 50%;
    bottom: 18px;
    transform: translateX(-50%);
    max-width: min(640px, 90%);
    padding: 8px 14px 8px 12px;
    border: 0;
    background: var(--tx-well) 0 0 / 128px 128px var(--well-0);
    box-shadow: inset 0 0 0 1px var(--steel-0), inset 3px 0 0 var(--hazard), var(--shadow-3);
    color: var(--lcd-text);
    font-size: var(--fs-sm);
    overflow-wrap: anywhere;
    animation: toast-in var(--dur-slow) var(--ease-clunk);
  }

  .toast .btn {
    flex: none;
  }

  @keyframes toast-in {
    from {
      opacity: 0;
      transform: translate(-50%, 12px);
    }
  }

  /* ---- Simple design (D-072, D-081): no frame, panels reach the window edge */
  :global(:root[data-design='simple']) .beam-v.frame,
  :global(:root[data-design='simple']) .beam-h.frame {
    display: none;
  }

  :global(:root[data-design='simple']) .swap {
    animation: none;
  }

  :global(:root[data-design='simple']) .drop-veil {
    border-image: none;
    border-color: transparent;
    border-radius: var(--r-lg);
    outline: 2px dashed var(--accent);
    outline-offset: -10px;
    background: var(--accent-soft);
    box-shadow: none;
    animation: none;
  }

  :global(:root[data-design='simple']) .toast {
    border-radius: var(--r-md);
    background: var(--surface-3);
    box-shadow: 0 0 0 1px var(--border-2), var(--shadow-2);
    color: var(--text-1);
  }
</style>

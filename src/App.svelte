<!--
  Root: loads tools and settings, routes between Home / Tool / Settings, and
  owns the app-wide intake: drag & drop anywhere, Ctrl+V, Ctrl+O, and launch
  requests from Explorer (docs/UX.md, "Ввод файлов").
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { getCurrentWebview } from '@tauri-apps/api/webview'

  import { errorText, setSystemLanguages, t } from './lib/i18n/index.svelte'
  import * as ipc from './lib/ipc'
  import { actionFor, isEditable } from './lib/keys'
  import { app, applyAppearance, deliverPaths, navigate, openFilesDialog, openTool, toast } from './lib/stores/app.svelte'
  import type { LaunchRequest } from './lib/types'
  import TitleBar from './lib/components/TitleBar.svelte'
  import Tooltip from './lib/components/Tooltip.svelte'
  import Home from './routes/Home.svelte'
  import Settings from './routes/Settings.svelte'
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
    } else {
      await deliverPaths(req.files)
    }
  }

  onMount(() => {
    const cleanups: Array<() => void> = []
    let disposed = false
    const addCleanup = (cleanup: () => void) => {
      if (disposed) cleanup()
      else cleanups.push(cleanup)
    }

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
      } catch (e) {
        if (!disposed) toast(errorText(ipc.asMoryError(e)))
      }

      if (disposed) return
      const unLaunch = await ipc.onLaunchRequest((req) => {
        if (!disposed) void handleLaunch(req)
      })
      addCleanup(unLaunch)

      if (disposed) return
      const unDrop = await getCurrentWebview().onDragDropEvent((event) => {
        if (disposed) return
        const p = event.payload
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
          void deliverPaths(p.paths, { x: p.position.x / dpr, y: p.position.y / dpr })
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
      else await deliverPaths(paths, pointer)
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  function onKey(e: KeyboardEvent): void {
    if (isEditable(e.target)) return
    switch (actionFor(e)) {
      case 'open':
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
        keyNav = true
        if (app.route.name !== 'home') navigate({ name: 'home' })
        break
      default:
        return
    }
    e.preventDefault()
  }

  // No browser menu (Back, Refresh, Print…) on right click; text fields keep
  // theirs for cut, copy and paste.
  function onContextMenu(e: MouseEvent): void {
    if (!isEditable(e.target)) e.preventDefault()
  }
</script>

<svelte:window
  onkeydown={onKey}
  onpointerdown={() => (keyNav = false)}
  oncontextmenu={onContextMenu}
  onpointermove={(e) => (pointer = { x: e.clientX, y: e.clientY })}
  onpointerleave={() => (pointer = undefined)}
/>

<div class="shell">
  <TitleBar />

  <div class="framed">
  <div class="beam-v frame" aria-hidden="true"></div>
  <div class="page">
    {#key routeKey}
      <div class="swap" class:instant={keyNav}>
        {#if app.route.name === 'home'}
          <Home />
        {:else if app.route.name === 'tool'}
          {#key app.route.tool}
            <ToolPage tool={app.route.tool} />
          {/key}
        {:else}
          <Settings />
        {/if}
      </div>
    {/key}
  </div>
  <div class="beam-v frame right" aria-hidden="true"></div>
  </div>
  <div class="beam-h frame" aria-hidden="true"></div>

  {#if dragging && !app.ownDropVeil}
    <div class="drop-veil" aria-hidden="true"></div>
  {/if}

  {#if app.toast}
    <div class="toast" role="status">{app.toast}</div>
  {/if}

  <Tooltip />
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

  /* Round iron bars (2.2.0) rusting on the edge that meets the page, with
     rust gathered in the four corners: the corner stains are layers over
     the ends of the bars (2.2.1). 2 px per texel. */
  .beam-v.frame {
    width: var(--frame);
    background:
      var(--tx-corner-lt) top / var(--frame) 96px no-repeat,
      var(--tx-corner-lb) bottom / var(--frame) 96px no-repeat,
      var(--tx-frame-v) 0 0 / var(--frame) 768px,
      var(--steel-2);
  }

  .beam-v.frame.right {
    background:
      var(--tx-corner-rt) top / var(--frame) 96px no-repeat,
      var(--tx-corner-rb) bottom / var(--frame) 96px no-repeat,
      var(--tx-frame-v-r) 0 0 / var(--frame) 768px,
      var(--steel-2);
  }

  .beam-h.frame {
    height: var(--frame);
    /* Bends in both bottom corners: the side girders turn into this one (2.2.3). */
    background:
      var(--tx-elbow-bl) left top / var(--frame) var(--frame) no-repeat,
      var(--tx-elbow-br) right top / var(--frame) var(--frame) no-repeat,
      var(--tx-corner-bl) left top / 96px var(--frame) no-repeat,
      var(--tx-corner-br) right top / 96px var(--frame) no-repeat,
      var(--tx-frame-h) 0 0 / 768px var(--frame),
      var(--steel-2);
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

  @keyframes toast-in {
    from {
      opacity: 0;
      transform: translate(-50%, 12px);
    }
  }
</style>

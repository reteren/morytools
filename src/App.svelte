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
  import Home from './routes/Home.svelte'
  import Settings from './routes/Settings.svelte'
  import ToolPage from './routes/ToolPage.svelte'

  let dragging = $state(false)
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
        navigate({ name: 'settings' })
        break
      case 'back':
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
  oncontextmenu={onContextMenu}
  onpointermove={(e) => (pointer = { x: e.clientX, y: e.clientY })}
  onpointerleave={() => (pointer = undefined)}
/>

<div class="shell">
  {#if app.route.name === 'home'}
    <Home />
    <button class="btn ghost settings" onclick={() => navigate({ name: 'settings' })} title="Ctrl+,">⚙</button>
  {:else if app.route.name === 'tool'}
    {#key app.route.tool}
      <ToolPage tool={app.route.tool} />
    {/key}
  {:else}
    <Settings />
  {/if}

  {#if dragging && !app.ownDropVeil}
    <div class="drop-veil" aria-hidden="true"></div>
  {/if}

  {#if app.toast}
    <div class="toast" role="status">{app.toast}</div>
  {/if}
</div>

<style>
  .shell {
    position: relative;
    height: 100%;
  }

  .settings {
    position: absolute;
    top: 16px;
    inset-inline-end: 16px;
    font-size: 18px;
  }

  .drop-veil {
    position: absolute;
    inset: 8px;
    border: 2px dashed var(--accent);
    border-radius: var(--r-lg);
    background: var(--accent-soft);
    pointer-events: none;
  }

  .toast {
    position: absolute;
    left: 50%;
    bottom: 18px;
    transform: translateX(-50%);
    max-width: min(640px, 90%);
    padding: 8px 14px;
    border: 1px solid var(--border-2);
    border-radius: var(--r-md);
    background: var(--surface-3);
    box-shadow: var(--shadow-2);
    font-size: var(--fs-sm);
    overflow-wrap: anywhere;
  }
</style>

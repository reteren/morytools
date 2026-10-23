<!--
  Root: loads tools and settings, routes between Home / Tool / Settings, and
  owns the app-wide intake: drag & drop anywhere, Ctrl+V, Ctrl+O, and launch
  requests from Explorer (docs/UX.md, "Ввод файлов").
-->
<script lang="ts">
  import { onMount } from 'svelte'
  import { getCurrentWebview } from '@tauri-apps/api/webview'
  import { open } from '@tauri-apps/plugin-dialog'

  import { errorText, setSystemLanguages } from './lib/i18n/index.svelte'
  import * as ipc from './lib/ipc'
  import { actionFor, isEditable } from './lib/keys'
  import { app, applyAppearance, deliverPaths, navigate, openTool, toast } from './lib/stores/app.svelte'
  import type { LaunchRequest } from './lib/types'
  import Home from './routes/Home.svelte'
  import Settings from './routes/Settings.svelte'
  import ToolPage from './routes/ToolPage.svelte'

  let dragging = $state(false)

  async function handleLaunch(req: LaunchRequest): Promise<void> {
    // Quick actions (headless) arrive in Phase 4; until then they open the tool.
    if (req.tool) {
      const files = req.files.length ? await ipc.probeFiles(req.files) : []
      openTool(req.tool, files)
    } else {
      await deliverPaths(req.files)
    }
  }

  onMount(() => {
    const cleanups: Array<() => void> = []

    ;(async () => {
      try {
        const [tools, settings, systemLanguages] = await Promise.all([
          ipc.listTools(),
          ipc.getSettings(),
          ipc.getSystemLanguages().catch(() => []),
        ])
        app.tools = tools
        app.settings = settings
        setSystemLanguages(systemLanguages)
        applyAppearance(settings)
        const initial = await ipc.takeInitialLaunch()
        if (initial) await handleLaunch(initial)
      } catch (e) {
        toast(errorText(ipc.asMoryError(e)))
      }

      const unLaunch = await ipc.onLaunchRequest((req) => void handleLaunch(req))
      cleanups.push(unLaunch)

      const unDrop = await getCurrentWebview().onDragDropEvent((event) => {
        const p = event.payload
        if (p.type === 'enter' || p.type === 'over') dragging = true
        else if (p.type === 'leave') dragging = false
        else if (p.type === 'drop') {
          dragging = false
          void deliverPaths(p.paths)
        }
      })
      cleanups.push(unDrop)
    })()

    return () => cleanups.forEach((fn) => fn())
  })

  async function openFiles(): Promise<void> {
    const picked = await open({ multiple: true })
    if (Array.isArray(picked)) await deliverPaths(picked)
    else if (typeof picked === 'string') await deliverPaths([picked])
  }

  async function paste(): Promise<void> {
    try {
      await deliverPaths(await ipc.pasteFromClipboard())
    } catch (e) {
      toast(errorText(ipc.asMoryError(e)))
    }
  }

  function onKey(e: KeyboardEvent): void {
    if (isEditable(e.target)) return
    switch (actionFor(e)) {
      case 'open':
        void openFiles()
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
</script>

<svelte:window onkeydown={onKey} />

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

  {#if dragging}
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

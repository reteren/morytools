<!--
  Tabs of the open tools (D-070), in the tool header between the title display
  and the vent. Every tool opened since start is a small readout here: click
  to switch, × or a middle click to close (the tool is unmounted and forgets
  its work; the Editor asks first when its picture is not saved).
  Ctrl+Tab / Ctrl+Shift+Tab and Ctrl+PageDown / PageUp switch, Ctrl+W closes
  (App.svelte). The tool on screen has no tab here: its name is on the
  display. Tabs keep their order; dragging a tab moves it (app.tabOrder).
  The same strip stands on the home screen, in the tab bay (Home.svelte).
-->
<script lang="ts">
  import TabStrip from './TabStrip.svelte'
  import { t } from '../i18n/index.svelte'
  import { app, closeTool, moveTab, navigate } from '../stores/app.svelte'
  import { TOOL_META } from '../tools/registry'
  import type { ToolId } from '../types'

  /** The tool whose header this strip is in, left out of the strip. */
  let { current }: { current?: ToolId } = $props()

  /** The tool on screen has no tab of its own: its name is already on the display (2.8.7, author). */
  const items = $derived(
    app.tabOrder.filter((id) => id !== current).map((id) => ({ id, name: t(`tool.${id}.name`), icon: TOOL_META[id].icon })),
  )
</script>

<TabStrip
  {items}
  label={t('tabs.label')}
  closeLabel={t('tabs.close')}
  onPick={(id) => navigate({ name: 'tool', tool: id as ToolId })}
  onClose={(id) => void closeTool(id as ToolId)}
  onMove={(id, before) => moveTab(id as ToolId, before as ToolId | null)}
/>

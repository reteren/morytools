<!--
  Frame around every tool: title bar with Back and the tool body. A tool that
  is not built yet shows its roadmap phase. To add a tool UI: create
  src/tools/<id>/<Name>Tool.svelte and add a branch below.
-->
<script lang="ts">
  import Icon from '../lib/components/Icon.svelte'
  import { t } from '../lib/i18n/index.svelte'
  import { navigate, toolInfo } from '../lib/stores/app.svelte'
  import { TOOL_META } from '../lib/tools/registry'
  import type { ToolId } from '../lib/types'
  import ColorPickerTool from '../tools/color-picker/ColorPickerTool.svelte'
  import CompressTool from '../tools/compress/CompressTool.svelte'
  import ConverterTool from '../tools/converter/ConverterTool.svelte'
  import CropStretchTool from '../tools/crop-stretch/CropStretchTool.svelte'
  import IcoGeneratorTool from '../tools/ico-generator/IcoGeneratorTool.svelte'
  import MetadataTool from '../tools/metadata/MetadataTool.svelte'
  import PdfEditorTool from '../tools/pdf-editor/PdfEditorTool.svelte'
  import RemoveBackgroundTool from '../tools/remove-background/RemoveBackgroundTool.svelte'
  import SpriteSheetTool from '../tools/sprite-sheet/SpriteSheetTool.svelte'
  import TextStylerTool from '../tools/text-styler/TextStylerTool.svelte'
  import TextureRipperTool from '../tools/texture-ripper/TextureRipperTool.svelte'
  import UpscaleTool from '../tools/upscale/UpscaleTool.svelte'
  import Planned from './Planned.svelte'

  let { tool }: { tool: ToolId } = $props()
  const status = $derived(toolInfo(tool)?.status ?? 'planned')
</script>

<div class="page">
  <header>
    <button class="btn ghost" onclick={() => navigate({ name: 'home' })} title="Esc">
      ← {t('nav.home')}
    </button>
    <span class="title"><Icon d={TOOL_META[tool].icon} size={18} /> {t(`tool.${tool}.name`)}</span>
    {#if status === 'preview'}<span class="badge">{t('badge.preview')}</span>{/if}
  </header>

  <div class="body">
    {#if tool === 'crop-stretch'}
      <CropStretchTool />
    {:else if tool === 'compress'}
      <CompressTool />
    {:else if tool === 'texture-ripper'}
      <TextureRipperTool />
    {:else if tool === 'upscale'}
      <UpscaleTool />
    {:else if tool === 'remove-background'}
      <RemoveBackgroundTool />
    {:else if tool === 'ico-generator'}
      <IcoGeneratorTool />
    {:else if tool === 'metadata'}
      <MetadataTool />
    {:else if tool === 'color-picker'}
      <ColorPickerTool />
    {:else if tool === 'sprite-sheet'}
      <SpriteSheetTool />
    {:else if tool === 'converter'}
      <ConverterTool />
    {:else if tool === 'text-styler'}
      <TextStylerTool />
    {:else if tool === 'pdf-editor'}
      <PdfEditorTool />
    {:else}
      <Planned {tool} />
    {/if}
  </div>
</div>

<style>
  .page {
    display: grid;
    grid-template-rows: auto 1fr;
    height: 100%;
  }

  header {
    display: flex;
    align-items: center;
    gap: 12px;
    height: 48px;
    padding: 0 12px;
    border-bottom: 1px solid var(--border-1);
    background: var(--panel);
  }

  .title {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    font-weight: 600;
  }

  .badge {
    font-size: var(--fs-2xs);
    color: var(--warn);
  }

  .body {
    min-height: 0;
  }
</style>

<!--
  Frame around every tool: title bar with Back and the tool body. A tool that
  is not built yet shows its roadmap phase. To add a tool UI: create
  src/tools/<id>/<Name>Tool.svelte and add a branch below.
-->
<script lang="ts">
  import Icon from '../lib/components/Icon.svelte'
  import { rustStyle, seedOf } from '../lib/rust'
  import { rustField } from '../lib/rustField'
  import { t } from '../lib/i18n/index.svelte'
  import { navigate, toolInfo } from '../lib/stores/app.svelte'
  import { TOOL_META } from '../lib/tools/registry'
  import type { ToolId } from '../lib/types'
  import ColorPickerTool from '../tools/color-picker/ColorPickerTool.svelte'
  import CompressTool from '../tools/compress/CompressTool.svelte'
  import ConverterTool from '../tools/converter/ConverterTool.svelte'
  import CropStretchTool from '../tools/crop-stretch/CropStretchTool.svelte'
  import EditorTool from '../tools/editor/EditorTool.svelte'
  import IcoGeneratorTool from '../tools/ico-generator/IcoGeneratorTool.svelte'
  import MetadataTool from '../tools/metadata/MetadataTool.svelte'
  import PdfEditorTool from '../tools/pdf-editor/PdfEditorTool.svelte'
  import RemoveBackgroundTool from '../tools/remove-background/RemoveBackgroundTool.svelte'
  import RepixTool from '../tools/repix/RepixTool.svelte'
  import SpriteSheetTool from '../tools/sprite-sheet/SpriteSheetTool.svelte'
  import TextStylerTool from '../tools/text-styler/TextStylerTool.svelte'
  import TextureRipperTool from '../tools/texture-ripper/TextureRipperTool.svelte'
  import UpscaleTool from '../tools/upscale/UpscaleTool.svelte'
  import Planned from './Planned.svelte'

  let { tool }: { tool: ToolId } = $props()
  const status = $derived(toolInfo(tool)?.status ?? 'planned')
</script>

<div class="page">
  <!-- Rust grows from the controls and the corners (2.5.6, src/lib/rustField.ts). -->
  <header
    class="plate"
    use:rustField={{
      seed: seedOf(`head-${tool}`),
      targets: '.back, .display, .badge .led, .vent',
      clean: '.badge .stamp',
      edges: [0.65, 0.95, 1, 0.95],
      edgeReach: 8,
      reach: 10,
      stains: 0.7,
      // The Editor's header is painted as the plate frames (2.6.6, author).
      blend: tool === 'editor',
    }}
  >
    <!-- In the Editor a yellow lamp like its other keys (2.6.8, author). -->
    <button class={tool === 'editor' ? 'led-key wide back' : 'btn back'} onclick={() => navigate({ name: 'home' })} title="Esc">
      <span class="arrow" aria-hidden="true"></span>{t('nav.home')}
    </button>
    <span class="display well">
      <span class="glyph"><Icon d={TOOL_META[tool].icon} size={16} /></span>
      <span class="title">{t(`tool.${tool}.name`)}</span>
    </span>
    {#if status === 'preview'}
      <span class="badge"><span class="led on" aria-hidden="true"></span><span class="stamp">{t('badge.preview')}</span></span>
    {/if}
    <span class="vent" aria-hidden="true"></span>
  </header>
  <div class="beam-h"></div>

  <div class="body" style={rustStyle(seedOf(tool), 2)}>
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
    {:else if tool === 'repix'}
      <RepixTool />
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
    {:else if tool === 'editor'}
      <EditorTool />
    {:else}
      <Planned {tool} />
    {/if}
  </div>
</div>

<style>
  .page {
    display: grid;
    grid-template-rows: auto auto 1fr;
    height: 100%;
  }

  header {
    display: flex;
    align-items: center;
    gap: 12px;
    height: 44px;
    padding: 0 10px;
    box-shadow: none;
  }

  .back {
    gap: 8px;
  }

  .back.led-key {
    display: inline-flex;
    align-items: center;
    height: 28px;
    padding: 0 12px 0 14px;
    font-weight: 700;
    font-size: var(--fs-sm);
  }

  .back.led-key .arrow {
    border-inline-end-color: currentColor;
    filter: drop-shadow(0 1px 0 rgb(255 250 210 / 0.6));
  }

  /* Held down, the label sinks a pixel with the lamp. */
  .back.led-key:active {
    padding: 1px 11px 0 15px;
  }

  /* A small pressed triangle instead of a text arrow. */
  .arrow {
    width: 0;
    height: 0;
    border-block: 4px solid transparent;
    border-inline-end: 6px solid var(--ink-plate);
    filter: drop-shadow(0 1px 0 var(--ink-emboss));
  }

  .display {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    height: 28px;
    min-width: 220px;
    padding: 0 12px 0 8px;
  }

  .glyph {
    animation: backlight var(--dur-slow) steps(4);
    display: inline-grid;
    color: var(--hazard);
  }

  /* On open the readout is printed onto the display left to right, one
     cell at a time, and the glyph's backlight flickers on. */
  .title {
    animation: readout 200ms steps(10, end);
    font-weight: 700;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    font-size: var(--fs-sm);
  }

  @keyframes backlight {
    0% {
      opacity: 0.2;
    }
    40% {
      opacity: 1;
    }
    60% {
      opacity: 0.5;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .title,
    .glyph {
      animation: none;
    }
  }

  .badge {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .badge .stamp {
    font-size: var(--fs-2xs);
  }

  .vent {
    flex: 1;
    align-self: center;
    height: 16px;
    max-width: 180px;
    margin-inline-start: auto;
    opacity: 0.85;
  }

  .body {
    min-height: 0;
  }
</style>

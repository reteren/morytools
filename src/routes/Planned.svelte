<script lang="ts">
  import Icon from '../lib/components/Icon.svelte'
  import { t } from '../lib/i18n/index.svelte'
  import { toolInfo } from '../lib/stores/app.svelte'
  import { TOOL_META } from '../lib/tools/registry'
  import type { ToolId } from '../lib/types'

  let { tool }: { tool: ToolId } = $props()
</script>

<div class="planned well">
  <span class="icon"><Icon d={TOOL_META[tool].icon} size={40} /></span>
  <h2>{t('planned.title', { phase: toolInfo(tool)?.phase ?? '?' })}</h2>
  <p class="muted">{t(`tool.${tool}.desc`)}</p>
  <p class="muted small">{t('planned.body', { id: tool })}</p>
</div>

<style>
  .planned {
    display: grid;
    place-items: center;
    align-content: center;
    gap: 6px;
    height: 100%;
    padding: 32px;
    text-align: center;
  }

  .icon {
    color: var(--hazard);
    opacity: 0.6;
    margin-bottom: 8px;
  }

  h2 {
    margin: 0;
    font-size: var(--fs-lg);
    letter-spacing: 0.06em;
    text-transform: uppercase;
  }

  p {
    margin: 0;
    max-width: 460px;
  }

  .small {
    font-size: var(--fs-sm);
  }
</style>

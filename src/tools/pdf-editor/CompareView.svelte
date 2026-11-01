<!--
  Compare PDF: both files side by side, page by page; lines only in the
  first are marked red, lines only in the second green.
-->
<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte'
  import * as ipc from '../../lib/ipc'
  import type { PdfChange, PdfComparison, PdfPage } from '../../lib/types'

  let {
    comparison,
    thumbsA,
    thumbsB,
    nameA,
    nameB,
    focus,
  }: {
    comparison: PdfComparison
    thumbsA: string[]
    thumbsB: string[]
    nameA: string
    nameB: string
    /** A change to scroll to. */
    focus: { side: 'a' | 'b'; change: PdfChange } | null
  } = $props()

  let scroller: HTMLDivElement

  const rows = $derived(Math.max(comparison.pagesA.length, comparison.pagesB.length))

  $effect(() => {
    if (!focus || !scroller) return
    const el = scroller.querySelector<HTMLElement>(`[data-page="${focus.side}-${focus.change.page}"]`)
    if (!el) return
    const p = (focus.side === 'a' ? comparison.pagesA : comparison.pagesB)[focus.change.page]
    const y = p ? (focus.change.line.y / p.height) * el.clientHeight : 0
    scroller.scrollTo({ top: el.offsetTop + y - scroller.clientHeight / 3, behavior: 'smooth' })
  })

  function box(page: PdfPage, c: PdfChange): string {
    const l = c.line
    return `left:${(l.x / page.width) * 100}%;top:${(l.y / page.height) * 100}%;width:${(l.width / page.width) * 100}%;height:${(l.height / page.height) * 100}%`
  }
</script>

<div class="compare" bind:this={scroller}>
  <div class="head small">
    <span class="name">{nameA}</span>
    <span class="name">{nameB}</span>
  </div>
  {#each { length: rows } as _, p (p)}
    <div class="row">
      {#each [{ side: 'a' as const, pages: comparison.pagesA, thumbs: thumbsA, changes: comparison.removed, cls: 'removed' }, { side: 'b' as const, pages: comparison.pagesB, thumbs: thumbsB, changes: comparison.added, cls: 'added' }] as col (col.side)}
        {@const page = col.pages[p]}
        <div class="cell">
          {#if page}
            <div class="sheet" data-page="{col.side}-{p}" style:aspect-ratio="{page.width} / {page.height}">
              {#if col.thumbs[p]}<img src={ipc.fileUrl(col.thumbs[p]!)} alt="" draggable="false" />{/if}
              {#each col.changes.filter((c) => c.page === p) as c, k (k)}
                <span class="hl {col.cls}" style={box(page, c)} title={c.line.text}></span>
              {/each}
            </div>
            <span class="small muted">{t('pdf.compare.page', { n: p + 1 })}</span>
          {:else}
            <span class="none small muted">{t('pdf.compare.noPage')}</span>
          {/if}
        </div>
      {/each}
    </div>
  {/each}
</div>

<style>
  .compare {
    height: 100%;
    overflow: auto;
    padding: 0 16px 16px;
  }

  .head {
    position: sticky;
    top: 0;
    z-index: 1;
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 16px;
    padding: 10px 0;
    /* sticky: pages scroll under it, so it needs the well's own colour */
    background: var(--well-1);
  }

  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .row {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 16px;
    margin-bottom: 16px;
  }

  .cell {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    min-width: 0;
  }

  .sheet {
    position: relative;
    width: 100%;
    background: var(--pdf-paper);
    box-shadow: var(--pdf-paper-shadow);
  }

  .sheet img {
    display: block;
    width: 100%;
    height: 100%;
  }

  .hl {
    position: absolute;
    border-radius: 2px;
  }

  .hl.removed {
    background: var(--pdf-removed);
  }

  .hl.added {
    background: var(--pdf-added);
  }

  .none {
    margin: auto;
  }

  .small {
    font-size: var(--fs-sm);
  }
</style>

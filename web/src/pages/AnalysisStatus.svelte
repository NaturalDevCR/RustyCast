<script lang="ts">
  import { Info } from '@lucide/svelte'
  import type { Snippet } from 'svelte'
  import { leaf } from '../lib/tree'
  import { span } from '../lib/format'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import Dialog from '../ui/Dialog.svelte'

  /**
   * One line of a fixed height, so that nothing around it moves when an analysis begins or ends.
   * The children are there while nothing is analyzed.
   */
  let { children }: { children: Snippet } = $props()

  const p = $derived(live.analysis)
  const left = $derived(p ? p.pending + p.rhythm_pending : 0)
  const total = $derived((p?.done ?? 0) + left)
  const percent = $derived(total ? Math.floor((100 * (p?.done ?? 0)) / total) : 0)
  const busy = $derived(left > 0)

  let shown = $state(false)
  let open = $state(false)
  $effect(() => {
    if (!busy) return
    // A few songs are ready before anybody could read this.
    const timer = setTimeout(() => (shown = true), 2000)
    return () => {
      clearTimeout(timer)
      shown = open = false
    }
  })
</script>

<div class="hint h-5 truncate">
  {#if p && shown}
    <button
      class="flex h-5 max-w-full items-center gap-1.5 hover:text-ink"
      title={t('analysis.details')}
      onclick={() => (open = true)}
    >
      <span class="num truncate">
        {t('analysis.progress', { done: p.done, total })} · {percent} %
      </span>
      <Info size={14} class="shrink-0" />
      <span class="sr-only">{t('analysis.details')}</span>
    </button>
  {:else}
    {@render children()}
  {/if}
</div>

{#if p && open}
  <Dialog title={t('analysis')} onclose={() => (open = false)}>
    <div class="flex flex-wrap items-baseline gap-x-3 gap-y-1">
      <strong class="grow font-medium">{t('analysis.progress', { done: p.done, total })}</strong>
      <span class="num hint">
        {percent} %
        {#if p.seconds_left != null}
          · {p.seconds_left < 60
            ? t('analysis.soon')
            : t('analysis.left', { time: span(p.seconds_left) })}{/if}
      </span>
    </div>
    <progress max={total} value={p.done} aria-label={t('analysis')}>
      {percent} %
    </progress>
    <div class="hint grid gap-1">
      {#if p.waiting}<p>{t('analysis.waiting')}</p>{/if}
      <p>
        {#if p.pending}{t('analysis.new', { n: p.pending })}{/if}
        {#if p.pending && p.rhythm_pending}·{/if}
        {#if p.rhythm_pending}{t('analysis.rhythm', { n: p.rhythm_pending })}{/if}
      </p>
      {#if p.current.length}
        <p class="truncate" title={p.current.join('\n')}>
          {t('analysis.now', { files: p.current.map(leaf).join(', ') })}
        </p>
      {/if}
    </div>
  </Dialog>
{/if}

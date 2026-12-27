<script lang="ts">
  import { leaf } from '../lib/tree'
  import { span } from '../lib/format'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'

  const p = $derived(live.analysis)
  const left = $derived(p ? p.pending + p.rhythm_pending : 0)
  const total = $derived((p?.done ?? 0) + left)
  const percent = $derived(total ? Math.floor((100 * (p?.done ?? 0)) / total) : 0)
</script>

{#if p && left}
  <section class="panel grid gap-3 p-4" aria-label={t('analysis')}>
    <div class="flex flex-wrap items-baseline gap-x-3 gap-y-1">
      <h2 class="grow">{t('analysis.progress', { done: p.done, total })}</h2>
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
  </section>
{/if}

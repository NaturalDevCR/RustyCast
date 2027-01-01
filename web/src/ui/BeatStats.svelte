<script lang="ts">
  import type { S } from '../lib/api'
  import { beatSummary, compareBeats } from '../lib/beatStats'
  import { lang, t } from '../lib/i18n.svelte'

  let { station }: { station: S['StationStatus'] } = $props()
  const modes: S['BeatMode'][] = ['conservative', 'smart', 'dj']
  const stats = $derived(compareBeats(station.beat_stats_by_mode ?? {}))
  const active = $derived(station.beat_mode)
  const overall = $derived(beatSummary(station.beat_stats))
  const summary = $derived(active ? stats[active] : overall)
  let picked = $state<S['BeatMode'] | null>(null)
  const selected = $derived(picked ?? active ?? modes.find((m) => stats[m].total) ?? 'smart')
  const detail = $derived(stats[selected])
  const format = (value: number, signed = false) =>
    value.toLocaleString(lang.code, {
      maximumFractionDigits: 1,
      signDisplay: signed ? 'exceptZero' : 'auto',
    })
</script>

{#if active || overall.total}
  <details class="border-t border-line px-5 py-3 text-sm">
    <summary class="cursor-pointer font-medium">
      {t('dj.synced')} · {active ? t(`entry.${active}`) : t('beat_match.all')} ·
      {#if summary.percent != null}
        {t('beat_match.count', { matched: summary.matched, total: summary.total })} · {format(
          summary.percent,
        )} %
      {:else}
        {t('beat_match.empty')}
      {/if}
    </summary>
    <div class="mt-3 grid grid-cols-3 gap-1.5" role="group" aria-label={t('beat_match.mode')}>
      {#each modes as mode (mode)}
        {const row = $derived(stats[mode])}
        <button
          type="button"
          aria-pressed={mode === selected}
          class="min-w-0 cursor-pointer rounded-lg border px-1 py-2 text-center hover:bg-ink/5 {mode ===
          selected
            ? 'border-accent bg-accent-soft'
            : 'border-line'}"
          onclick={() => (picked = mode)}
        >
          <span class="block text-xs font-medium break-words">{t(`entry.${mode}`)}</span>
          <span class="num block text-lg font-semibold">
            {row.percent == null ? '—' : format(row.percent) + ' %'}
          </span>
          <span class="num block text-xs text-soft">{row.matched} / {row.total}</span>
        </button>
      {/each}
    </div>
    {#if stats.difference != null}
      <p class="mt-3 font-medium">
        {t('beat_match.delta', { diff: format(stats.difference, true) })}
      </p>
    {/if}
    <p class="hint mt-2">{t('beat_match.saved')}</p>
    <h3 class="mt-3 text-sm font-medium">
      {t(`entry.${selected}`)} · {detail.total
        ? t('beat_match.count', { matched: detail.matched, total: detail.total })
        : t('beat_match.empty')}
    </h3>
    {#if detail.total}
      <dl class="mt-2 grid gap-1">
        {#each Object.entries(detail.counts).sort((a, b) => b[1] - a[1]) as [outcome, n] (outcome)}
          <div class="flex justify-between gap-2">
            <dt>{t(`beat_match.${outcome as S['BeatOutcome']}`)}</dt>
            <dd class="num shrink-0">{n} · {format((100 * n) / detail.total)} %</dd>
          </div>
        {/each}
      </dl>
      {#if detail.counts.energy}
        <p class="hint mt-2">{t('beat_match.energy_hint')}</p>
      {/if}
    {/if}
  </details>
{/if}

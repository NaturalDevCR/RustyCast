<script lang="ts">
  import { Download } from '@lucide/svelte'
  import { api, ok, type S } from '../lib/api'
  import { clock, dateTime, song } from '../lib/format'
  import { lang, t } from '../lib/i18n.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Empty from '../ui/Empty.svelte'
  import { sourceText } from '../ui/state'

  let { id }: { id: number } = $props()
  const LIMIT = 100

  let date = $state('')
  let list = $state.raw<S['HistoryEntry'][] | null>(null)
  let more = $state(false)
  let days = $state(1)
  let audience = $state.raw<S['AudienceHour'][]>([])
  let hover = $state<number | null>(null)

  const range = $derived.by(() => {
    if (!date) return {}
    const from = new Date(`${date}T00:00`)
    const to = new Date(from)
    to.setDate(to.getDate() + 1)
    return { from: from.getTime() / 1000, to: to.getTime() / 1000 }
  })
  async function load(before?: number) {
    await attempt(async () => {
      const params = { path: { station: id }, query: { ...range, before, limit: LIMIT } }
      const page = await ok(api.GET('/api/v1/stations/{station}/history', { params }))
      list = before ? [...(list ?? []), ...page] : page
      more = page.length === LIMIT
    })
  }
  $effect(() => {
    void range
    load()
  })
  $effect(() => {
    const params = { path: { station: id }, query: { days } }
    attempt(async () => {
      audience = await ok(api.GET('/api/v1/stations/{station}/audience', { params }))
    })
  })

  /** One bar per hour, or per day when there would be too many. */
  const bars = $derived.by(() => {
    const step = days > 7 ? 86400 : 3600
    const shift = new Date().getTimezoneOffset() * 60
    const slot = (at: number) => Math.floor((at - shift) / step)
    const last = slot(Date.now() / 1000)
    const count = (days * 86400) / step
    return Array.from({ length: count }, (_, i) => {
      const n = last - count + 1 + i
      const hours = audience.filter((a) => slot(a.hour) === n)
      return {
        at: n * step + shift,
        average: hours.reduce((sum, a) => sum + a.average, 0) / (hours.length || 1),
        peak: Math.max(0, ...hours.map((a) => a.peak)),
      }
    })
  })
  const top = $derived.by(() => {
    const max = Math.max(1, ...bars.map((b) => b.average))
    const steps = [1, 2, 4, 5, 10, 20, 40, 50, 100, 200, 400, 500, 1000, 2000, 5000, 10000, 100000]
    return steps.find((s) => s >= max)!
  })
  const label = (at: number, long = false) =>
    new Date(at * 1000).toLocaleString(
      lang.code,
      days > 7
        ? { day: 'numeric', month: 'short' }
        : days > 1 && !long
          ? { weekday: 'short', day: 'numeric' }
          : {
              ...(long && { weekday: 'short', day: 'numeric' }),
              hour: '2-digit',
              minute: '2-digit',
            },
    )
  const number = (n: number) => n.toLocaleString(lang.code, { maximumFractionDigits: 1 })
  const every = $derived(days === 1 ? 4 : days === 7 ? 24 : 5)
</script>

<h1>{t('nav.history')}</h1>

<section class="panel grid gap-3 p-4">
  <div class="flex flex-wrap items-center justify-between gap-3">
    <h2>{t('audience')}</h2>
    <div class="flex gap-1" role="group" aria-label={t('audience.range')}>
      {#each [1, 7, 30] as d (d)}
        <button
          class="btn {days === d ? 'btn-primary' : ''}"
          aria-pressed={days === d}
          onclick={() => (days = d)}
        >
          {d === 1 ? '24 h' : t('days.n', { n: d })}
        </button>
      {/each}
    </div>
  </div>
  <div class="grid grid-cols-[auto_minmax(0,1fr)] gap-x-2">
    <div class="num flex flex-col justify-between text-right text-xs text-soft">
      <span class="-translate-y-1/2">{number(top)}</span><span class="translate-y-1/2">0</span>
    </div>
    <div
      class="relative flex h-40 items-end border-t border-b border-line"
      role="img"
      aria-label={t('audience.chart')}
      onmouseleave={() => (hover = null)}
    >
      {#each bars as b, i (b.at)}
        <span
          class="flex h-full flex-1 items-end px-px"
          role="presentation"
          onmouseenter={() => (hover = i)}
        >
          <span
            class="mx-auto w-full max-w-6 rounded-t {hover === i ? 'bg-ink' : 'bg-accent'}"
            style:height="{(b.average / top) * 100}%"
          ></span>
        </span>
      {/each}
      {#if hover !== null && bars[hover]}
        {const b = $derived(bars[hover]!)}
        <div
          class="pointer-events-none absolute top-1 z-10 rounded-md border border-line bg-raised px-3 py-1.5 text-sm whitespace-nowrap shadow"
          style:left="{((hover + 0.5) / bars.length) * 100}%"
          style:translate="{hover > bars.length / 2 ? 'calc(-100% - 8px)' : '8px'} 0"
        >
          <div class="font-medium">{label(b.at, true)}</div>
          <div class="num text-soft">
            {t('audience.average')}: {number(b.average)} · {t('audience.peak')}: {b.peak}
          </div>
        </div>
      {/if}
    </div>
    <span></span>
    <div class="num relative h-5 text-xs text-soft">
      {#each bars as b, i (b.at)}
        {#if i % every === 0}
          <span class="absolute top-1" style:left="{(i / bars.length) * 100}%">{label(b.at)}</span>
        {/if}
      {/each}
    </div>
  </div>
  <details>
    <summary class="hint">{t('table')}</summary>
    <div class="mt-2 max-h-64 overflow-y-auto">
      <table class="table num">
        <thead>
          <tr><th>{t('time')}</th><th>{t('audience.average')}</th><th>{t('audience.peak')}</th></tr>
        </thead>
        <tbody>
          {#each bars.filter((b) => b.peak) as b (b.at)}
            <tr><td>{label(b.at, true)}</td><td>{number(b.average)}</td><td>{b.peak}</td></tr>
          {/each}
        </tbody>
      </table>
    </div>
  </details>
</section>

<section class="panel">
  <div class="flex flex-wrap items-center gap-3 p-4">
    <h2 class="grow">{t('history.played')}</h2>
    <input type="date" class="input w-auto!" bind:value={date} aria-label={t('history.date')} />
    <a
      class="btn"
      download
      href="/api/v1/stations/{id}/history.csv{range.from
        ? `?from=${range.from}&to=${range.to}`
        : ''}"
    >
      <Download size={18} />CSV
    </a>
  </div>
  <div class="overflow-x-auto border-t border-line">
    <table class="table">
      <thead>
        <tr>
          <th>{t('time')}</th><th>{t('track')}</th><th>{t('history.source')}</th>
          <th class="text-right!">{t('duration')}</th><th class="text-right!">{t('listeners')}</th>
        </tr>
      </thead>
      <tbody>
        {#each list ?? [] as h (h.id)}
          <tr>
            <td class="num whitespace-nowrap text-soft">{dateTime(h.started_at)}</td>
            <td class="min-w-52">
              {song(h)}
              {#if h.ending === 'skipped' || h.ending === 'broken'}
                <span class="tag">{t(`ending.${h.ending}`)}</span>
              {/if}
            </td>
            <td class="text-soft">{sourceText(h.source, h.playlist)}</td>
            <td class="num text-right">{clock(h.seconds)}</td>
            <td class="num text-right">{h.listeners}</td>
          </tr>
        {/each}
      </tbody>
    </table>
    {#if list && !list.length}<Empty text={t('history.empty')} />{/if}
  </div>
</section>
{#if more}
  <button class="btn justify-self-center" onclick={() => load(list?.at(-1)?.id)}>
    {t('more')}
  </button>
{/if}

<script lang="ts">
  import { ChevronLeft, ChevronRight, Plus } from '@lucide/svelte'
  import { api, ok, type S } from '../lib/api'
  import { lang, presetName, t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { route } from '../lib/route.svelte'
  import { attempt } from '../lib/toast.svelte'
  import { addDays, covered, DAY, resolve, spans, WEEK, weekday, type Span } from '../lib/week'
  import { dayNames, hours, kindText } from '../ui/kind'
  import { colorOf } from '../ui/state'
  import Timeline, { type Bar, type Row } from '../ui/Timeline.svelte'
  import ClockwheelDialog from './ClockwheelDialog.svelte'
  import PlaylistDialog from './PlaylistDialog.svelte'

  let { id }: { id: number } = $props()
  const params = $derived({ path: { station: id } })
  const manager = $derived(live.can('manager'))

  let playlists = $state.raw<S['Playlist'][]>([])
  let wheels = $state.raw<S['Clockwheel'][]>([])
  let station = $state.raw<S['Station'] | null>(null)
  let presets = $state.raw<S['PresetInfo'][]>([])
  let playlist = $state.raw<S['Playlist'] | null>(null)
  let start = $state.raw<S['Window'] | null>(null)
  let wheel = $state.raw<S['Clockwheel'] | 'new' | null>(null)

  const load = () =>
    attempt(async () => {
      ;[playlists, wheels, station, presets] = await Promise.all([
        ok(api.GET('/api/v1/stations/{station}/playlists', { params })),
        ok(api.GET('/api/v1/stations/{station}/clockwheels', { params })),
        ok(api.GET('/api/v1/stations/{station}/settings', { params })),
        ok(api.GET('/api/v1/presets')),
      ])
    })
  $effect(() => {
    load()
  })

  // The present, where the station is.
  const local = $derived.by(() => {
    const zone = station?.settings.timezone || undefined
    // The Swedish notation is 2026-12-26 05:14:00.
    const [date, time] = new Date(live.now).toLocaleString('sv', { timeZone: zone }).split(' ')
    return { date: date!, minute: Number(time!.slice(0, 2)) * 60 + Number(time!.slice(3, 5)) }
  })
  let chosen = $state<string | null>(null)
  let view = $state<'day' | 'week'>(matchMedia('(min-width: 48rem)').matches ? 'week' : 'day')
  const date = $derived(chosen ?? local.date)
  const monday = $derived(addDays(date, -weekday(date)))
  const begin = $derived(view === 'week' ? 0 : weekday(date) * DAY)
  const length = $derived(view === 'week' ? WEEK : DAY)
  const today = $derived((Date.parse(local.date) - Date.parse(monday)) / 86_400_000)
  const now = $derived.by(() => {
    const minute = today * DAY + local.minute
    return minute >= begin && minute < begin + length ? minute : null
  })
  const move = (by: number) => (chosen = addDays(date, by * (view === 'week' ? 7 : 1)))

  const show = (d: string, options: Intl.DateTimeFormatOptions) =>
    new Date(`${d}T00:00:00Z`).toLocaleDateString(lang.code, { ...options, timeZone: 'UTC' })
  const heading = $derived(
    view === 'day'
      ? show(date, { weekday: 'long', day: 'numeric', month: 'long' })
      : `${show(monday, { day: 'numeric', month: 'short' })} – ${show(addDays(monday, 6), { day: 'numeric', month: 'short', year: 'numeric' })}`,
  )
  const heads = $derived(
    view === 'week'
      ? dayNames().map((text, d) => ({
          at: d * DAY,
          text,
          note: show(addDays(monday, d), { day: 'numeric' }),
          active: d === today,
          open: () => {
            chosen = addDays(monday, d)
            view = 'day'
          },
        }))
      : Array.from({ length: 12 }, (_, i) => ({
          at: begin + i * 120,
          text: `${String(i * 2).padStart(2, '0')}:00`,
        })),
  )

  const clock = (m: number) =>
    `${String(Math.floor(m / 60) % 24).padStart(2, '0')}:${String(m % 60).padStart(2, '0')}`
  const between = (s: { from: number; to: number }) =>
    s.to - s.from >= DAY && s.from % DAY === 0
      ? t('schedule.always')
      : `${clock(s.from)}–${clock(s.to)}`

  type Item = {
    key: string
    name: string
    color: string
    kind: S['PlaylistKind']['type'] | 'clockwheel'
    priority: number
    spans: Span[]
    empty: boolean
    note: string
    every?: Bar['every']
    open?: () => void
  }
  const items = $derived.by(() => {
    const list: Item[] = []
    for (const p of playlists) {
      const kind = p.settings.kind
      if (!p.enabled || kind.type === 'manual') continue
      const timed = kind.type === 'scheduled' ? [] : [kindText(kind)]
      list.push({
        key: `p${p.id}`,
        name: p.name,
        color: colorOf(p),
        kind: kind.type,
        priority: p.settings.priority ?? 0,
        spans: spans(p.settings.windows, monday),
        empty: !p.tracks,
        note: [...timed, hours(p.settings.windows)].join(' · '),
        every:
          kind.type === 'every_minutes'
            ? { period: kind.minutes, offset: 0 }
            : kind.type === 'hourly'
              ? { period: 60, offset: kind.minute }
              : undefined,
        open: manager ? () => (playlist = p) : undefined,
      })
    }
    for (const w of wheels) {
      if (!w.enabled) continue
      list.push({
        key: `w${w.id}`,
        name: w.name,
        color: colorOf(w),
        kind: 'clockwheel',
        priority: w.settings.priority ?? 0,
        spans: spans(w.settings.windows, monday),
        empty: !w.settings.steps?.length,
        note: `${t('clockwheel')} · ${hours(w.settings.windows)}`,
        open: manager ? () => (wheel = w) : undefined,
      })
    }
    return list
  })
  const programs = $derived(items.filter((i) => i.kind === 'scheduled' || i.kind === 'clockwheel'))
  const rotation = $derived(items.filter((i) => i.kind === 'rotation'))
  const closed = $derived(
    station?.settings.closed?.length ? spans(station.settings.closed, monday) : [],
  )
  const slots = $derived(
    resolve(
      programs.filter((p) => !p.empty),
      rotation.filter((p) => !p.empty),
      closed,
    ),
  )

  const rows = $derived.by(() => {
    const line = (i: Item, group?: string): Row => ({
      key: i.key,
      name: i.name,
      color: i.color,
      group,
      open: i.open,
      note: i.empty ? `${i.note} · ${t('schedule.no_tracks')}` : i.note,
      badge: i.priority ? t('schedule.priority', { n: i.priority }) : undefined,
      bars: i.spans.map((s) => {
        const hidden = i.every || i.kind === 'every_songs' ? [] : covered(i.key, [s], slots)
        return {
          from: s.from,
          to: s.to,
          text: between(s),
          title: `${i.name}, ${between(s)}${hidden.length ? `. ${hidden.map(between).join(', ')}: ${t('schedule.covered')}` : ''}`,
          colors: [i.color],
          look: 'plain',
          every: i.every,
          covered: hidden,
          open: i.open,
        }
      }),
    })
    const byKey = new Map(items.map((i) => [i.key, i]))
    const heard: Row = {
      key: 'heard',
      name: t('schedule.result'),
      note: '',
      bars: slots.map((s) => {
        const playing = s.keys.map((k) => byKey.get(k)!)
        const text = s.closed
          ? t('state.closed')
          : playing.map((p) => p.name).join(' + ') || t('schedule.nothing')
        return {
          from: s.from,
          to: s.to,
          text,
          title: `${text}, ${between(s)}`,
          colors: playing.map((p) => p.color),
          look: s.closed ? 'closed' : playing.length ? 'strong' : 'empty',
          open: playing.length === 1 ? playing[0]!.open : undefined,
        }
      }),
    }
    const group = (list: Item[], name: string) => list.map((i, n) => line(i, n ? undefined : name))
    const strongest = [...programs].sort((a, b) => b.priority - a.priority)
    const spots = items.filter((i) => !programs.includes(i) && !rotation.includes(i))
    const result = [
      heard,
      ...group(strongest, t('schedule.programs')),
      ...group(rotation, t('schedule.rotation')),
      ...group(spots, t('schedule.spots')),
    ]
    const settings = manager ? () => route.go(`/s/${id}/settings`) : undefined
    const other: Row[] = []
    const sounds = station?.settings.dsp_schedule ?? []
    if (sounds.length) {
      other.push({
        key: 'sound',
        name: t('nav.sound'),
        note: sounds.map((x) => hours([x.window])).join(' · '),
        open: settings,
        // The first one that fits is used, so it lies on top.
        bars: sounds.toReversed().flatMap((x) => {
          const name = presetName(presets.find((p) => p.id === x.preset)?.name ?? x.preset)
          return spans([x.window], monday).map((s) => ({
            from: s.from,
            to: s.to,
            text: name,
            title: `${name}, ${between(s)}`,
            colors: ['var(--soft)'],
            look: 'plain' as const,
            open: settings,
          }))
        }),
      })
    }
    if (closed.length) {
      other.push({
        key: 'closed',
        name: t('state.closed'),
        note: hours(station?.settings.closed),
        open: settings,
        bars: closed.map((s) => ({
          from: s.from,
          to: s.to,
          text: between(s),
          title: `${t('state.closed')}, ${between(s)}`,
          colors: [],
          look: 'closed',
          open: settings,
        })),
      })
    }
    if (other[0]) other[0].group = t('schedule.other')
    const all = [...result, ...other]
    // A day only shows what happens on it. The names of groups move to the next line.
    const today = all.filter((r) => r.bars.some((b) => b.to > begin && b.from < begin + length))
    for (const r of all) {
      if (!r.group || today.includes(r)) continue
      const next = today.find((x) => all.indexOf(x) > all.indexOf(r))
      if (next && !next.group) next.group = r.group
    }
    return today
  })

  function add(from: number) {
    const end = (from + 120) % DAY
    start = { from: clock(from), to: clock(end), days: [Math.floor(from / DAY) + 1] }
  }
</script>

<header class="flex flex-wrap items-center justify-between gap-3">
  <h1>{t('nav.schedule')}</h1>
  {#if manager}
    <div class="flex flex-wrap gap-2">
      <button class="btn" onclick={() => (wheel = 'new')}>
        <Plus size={16} />{t('clockwheel.new')}
      </button>
      <button
        class="btn btn-primary"
        onclick={() => (start = { from: '08:00', to: '12:00', days: [] })}
      >
        <Plus size={16} />{t('schedule.new')}
      </button>
    </div>
  {/if}
</header>

<section class="panel" aria-label={t('nav.schedule')}>
  <div class="flex flex-wrap items-center gap-2 border-b border-line px-3 py-2.5">
    <button class="icon-btn" onclick={() => move(-1)} aria-label={t('schedule.before')}>
      <ChevronLeft size={18} />
    </button>
    <button class="icon-btn" onclick={() => move(1)} aria-label={t('schedule.after')}>
      <ChevronRight size={18} />
    </button>
    <span class="num min-w-40 grow text-base font-semibold tracking-tight first-letter:uppercase">
      {heading}
    </span>
    {#if chosen && chosen !== local.date}
      <button class="btn" onclick={() => (chosen = null)}>{t('schedule.today')}</button>
    {/if}
    <div class="segments">
      <button aria-pressed={view === 'day'} onclick={() => (view = 'day')}>
        {t('schedule.day')}
      </button>
      <button aria-pressed={view === 'week'} onclick={() => (view = 'week')}>
        {t('schedule.week')}
      </button>
    </div>
  </div>
  {#if station}
    <Timeline {rows} {begin} {length} {now} {heads} onadd={manager ? add : undefined} />
  {/if}
</section>
<p class="hint max-w-prose">{t('schedule.help')}</p>

{#if playlist || start}
  <PlaylistDialog
    station={id}
    playlist={playlist ?? undefined}
    start={start ?? undefined}
    onclose={() => (playlist = start = null)}
    onsaved={(p) => (start && p ? route.go(`/s/${id}/playlists/${p.id}`) : load())}
  />
{/if}
{#if wheel}
  <ClockwheelDialog
    station={id}
    wheel={wheel === 'new' ? undefined : wheel}
    {playlists}
    onclose={() => (wheel = null)}
    onsaved={load}
  />
{/if}

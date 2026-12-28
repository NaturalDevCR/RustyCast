<script lang="ts">
  import {
    AudioLines,
    ChevronLeft,
    ChevronRight,
    Megaphone,
    Plus,
    Repeat,
    TriangleAlert,
    Undo2,
  } from '@lucide/svelte'
  import { api, ok, type S } from '../lib/api'
  import { lang, presetName, t } from '../lib/i18n.svelte'
  import { colorsOf } from '../lib/colors'
  import { live } from '../lib/live.svelte'
  import { span } from '../lib/format'
  import { route } from '../lib/route.svelte'
  import { attempt, toasts } from '../lib/toast.svelte'
  import {
    addDays,
    blocks,
    clock,
    covered,
    DAY,
    insert,
    moved,
    remove,
    resolve,
    spans,
    weekday,
  } from '../lib/week'
  import { ask } from '../ui/ask.svelte'
  import Calendar, { type Item, type Point, type Shown, type Times } from '../ui/Calendar.svelte'
  import { enough, excess } from '../ui/enough'
  import { dayNames, hours, kindText } from '../ui/kind'
  import BlockDialog from './BlockDialog.svelte'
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
  /** Hours in the dialog, which belong to a block unless they are new. */
  let editing = $state.raw<{ block: Shown | null; window: S['Window'] } | null>(null)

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
  const today = $derived((Date.parse(local.date) - Date.parse(monday)) / 86_400_000)
  const now = $derived(today >= 0 && today < 7 ? today * DAY + local.minute : null)
  const move = (by: number) => (chosen = addDays(date, by * (view === 'week' ? 7 : 1)))

  const show = (d: string, options: Intl.DateTimeFormatOptions) =>
    new Date(`${d}T00:00:00Z`).toLocaleDateString(lang.code, { ...options, timeZone: 'UTC' })
  const heading = $derived(
    view === 'day'
      ? show(date, { weekday: 'long', day: 'numeric', month: 'long' })
      : `${show(monday, { day: 'numeric', month: 'short' })} – ${show(addDays(monday, 6), { day: 'numeric', month: 'short', year: 'numeric' })}`,
  )
  const days = $derived(
    dayNames()
      .map((text, d) => ({
        at: d,
        text,
        note: show(addDays(monday, d), { day: 'numeric' }),
        active: d === today,
        open:
          view === 'week'
            ? () => {
                chosen = addDays(monday, d)
                view = 'day'
              }
            : undefined,
      }))
      .filter((d) => view === 'week' || d.at === weekday(date)),
  )

  type Entry = Item & {
    kind: S['PlaylistKind']['type'] | 'clockwheel'
    enabled: boolean
    windows: S['Window'][]
  }
  const entries = $derived.by(() => {
    const [listColors, wheelColors] = colorsOf(playlists, wheels)
    const list: Entry[] = playlists.map((p) => {
      const { kind, windows = [], priority = 0 } = p.settings
      const timed = kind.type === 'scheduled' ? [] : [kindText(kind)]
      const when = kind.type === 'manual' ? [] : [hours(windows)]
      return {
        key: `p${p.id}`,
        name: p.name,
        color: listColors!.get(p.id)!,
        soft: kind.type === 'rotation',
        // Announcements are not about how long they last.
        note: [...timed, ...when, ...(timed.length || !p.tracks ? [] : [span(p.seconds)])].join(
          ' · ',
        ),
        warning: p.tracks ? undefined : t('schedule.no_tracks'),
        priority,
        kind: kind.type,
        enabled: p.enabled,
        windows,
      }
    })
    for (const w of wheels) {
      list.push({
        key: `w${w.id}`,
        name: w.name,
        color: wheelColors!.get(w.id)!,
        soft: false,
        note: `${t('clockwheel')} · ${hours(w.settings.windows)}`,
        warning: w.settings.steps?.length ? undefined : t('schedule.no_tracks'),
        priority: w.settings.priority ?? 0,
        kind: 'clockwheel',
        enabled: w.enabled,
        windows: w.settings.windows ?? [],
      })
    }
    return list
  })
  const program = (e: Entry) => e.kind === 'scheduled' || e.kind === 'clockwheel'
  const spot = (e: Entry) => ['every_songs', 'every_minutes', 'hourly'].includes(e.kind)
  const active = $derived(entries.filter((e) => e.enabled && e.kind !== 'manual'))

  const closed = $derived(
    station?.settings.closed?.length ? spans(station.settings.closed, monday) : [],
  )
  const slots = $derived.by(() => {
    const heard = active
      .filter((e) => !e.warning)
      .map((e) => ({ ...e, spans: spans(e.windows, monday) }))
    return resolve(
      heard.filter(program),
      heard.filter((e) => e.kind === 'rotation'),
      closed,
    )
  })
  const silent = $derived(slots.some((s) => !s.closed && !s.keys.length))
  // Spots come between the songs of others, so they are listed above instead of taking up room.
  const shown = $derived(
    active
      .filter((e) => !spot(e))
      .flatMap((item) =>
        blocks(item.windows, monday).map((b): Shown => {
          const span = { from: Math.max(0, b.from), to: b.to, since: b.from }
          return {
            ...b,
            id: `${item.key}/${b.window}/${b.day}`,
            item,
            covered: covered(item.key, [span], slots),
          }
        }),
      ),
  )
  const always = $derived(active.filter((e) => !spot(e) && !e.windows.length))
  const spots = $derived(active.filter(spot))
  const lists = $derived(
    [
      { name: t('schedule.programs'), items: entries.filter((e) => e.kind === 'scheduled') },
      { name: t('schedule.rotation'), items: entries.filter((e) => e.kind === 'rotation') },
      { name: t('schedule.wheels'), items: entries.filter((e) => e.kind === 'clockwheel') },
      { name: t('schedule.spots'), items: entries.filter(spot) },
      { name: t('kind.manual'), items: entries.filter((e) => e.kind === 'manual') },
    ].filter((g) => g.items.length),
  )

  function open(key: string) {
    if (key[0] === 'p') playlist = playlists.find((p) => `p${p.id}` === key) ?? null
    else wheel = wheels.find((w) => `w${w.id}` === key) ?? null
  }

  // Storing hours. Everything can be undone, because dragging goes wrong easily.
  type Before = { playlists: S['Playlist'][]; wheels: S['Clockwheel'][] }
  let before = $state.raw<Before | null>(null)
  const put = (list: Before) =>
    Promise.all([
      ...list.playlists.map(({ id: playlist, name, enabled, settings }) =>
        ok(
          api.PUT('/api/v1/stations/{station}/playlists/{playlist}', {
            params: { path: { station: id, playlist } },
            body: { name, enabled, settings },
          }),
        ),
      ),
      ...list.wheels.map(({ id: clockwheel, name, enabled, settings }) =>
        ok(
          api.PUT('/api/v1/stations/{station}/clockwheels/{clockwheel}', {
            params: { path: { station: id, clockwheel } },
            body: { name, enabled, settings },
          }),
        ),
      ),
    ])
  async function store(changes: Record<string, S['Window'][]>) {
    const old: Before = {
      playlists: playlists.filter((p) => changes[`p${p.id}`]),
      wheels: wheels.filter((w) => changes[`w${w.id}`]),
    }
    const idle: string[] = []
    const next: Before = {
      playlists: old.playlists.map((p) => {
        const windows = changes[`p${p.id}`]!
        let { kind } = p.settings
        if (!windows.length) {
          // Without hours it would play all the time.
          kind = { type: 'manual' }
          idle.push(p.name)
        } else if (
          kind.type === 'manual' ||
          (kind.type === 'rotation' && !p.settings.windows?.length)
        )
          kind = { type: 'scheduled' }
        return { ...p, enabled: true, settings: { ...p.settings, kind, windows } }
      }),
      wheels: old.wheels.map((w) => {
        const windows = changes[`w${w.id}`]!
        if (!windows.length) idle.push(w.name)
        return { ...w, enabled: windows.length > 0, settings: { ...w.settings, windows } }
      }),
    }
    const done = await attempt(() => put(next))
    if (done) {
      before = old
      for (const name of idle) toasts.show(t('schedule.idle', { name }))
    }
    await load()
  }
  async function undo() {
    const old = before
    before = null
    if (old) await attempt(() => put(old), t('schedule.undone'))
    await load()
  }

  const windowsOf = (key: string) => entries.find((e) => e.key === key)!.windows
  /** Whoever plays all the time now gets hours, which is a bigger change than it looks. */
  async function agree(key: string): Promise<boolean> {
    const e = entries.find((x) => x.key === key)!
    if (!e.enabled || e.kind === 'manual' || e.windows.length) return true
    return ask(t('schedule.only_ask', { name: e.name }), t('schedule.only'))
  }

  const playlistOf = (key: string) => playlists.find((p) => `p${p.id}` === key)
  /** Whether a playlist has enough songs for its new hours, or somebody accepts that it has not. */
  async function fits(key: string, windows: S['Window'][]): Promise<boolean> {
    const p = playlistOf(key)
    return !p || enough(p, windows)
  }

  /** Which days a change is meant for. */
  let choice = $state.raw<{ at: Point; day: string; answer: (all: boolean | null) => void } | null>(
    null,
  )
  function which(block: Shown, at: Point): Promise<boolean | null> {
    const count = block.item && windowsOf(block.item.key)[block.window]?.days?.length
    if (count === 1) return Promise.resolve(true)
    const day = new Date(2024, 0, ((block.day + 7) % 7) + 1).toLocaleDateString(lang.code, {
      weekday: 'long',
    })
    return new Promise((resolve) => {
      choice = {
        at,
        day,
        answer: (all) => {
          choice = null
          resolve(all)
        },
      }
    })
  }

  async function place(block: Shown, times: Times, copy: boolean, at: Point) {
    const all = await which(block, at)
    if (all === null) return
    const { key } = block.item
    const windows = windowsOf(key)
    const rest = copy ? windows : remove(windows, block, all)
    const next = insert(rest, moved(windows, block, times, all))
    if (await fits(key, next)) await store({ [key]: next })
  }
  async function assign(block: Shown, key: string, at: Point) {
    const all = await which(block, at)
    if (all === null || !(await agree(key))) return
    const windows = windowsOf(block.item.key)
    const next = insert(windowsOf(key), moved(windows, block, block, all))
    if (!(await fits(key, next))) return
    await store({ [block.item.key]: remove(windows, block, all), [key]: next })
  }
  const windowAt = ({ from, to }: Times): S['Window'] => ({
    from: clock(from),
    to: clock(to),
    days: [(Math.floor(from / DAY) % 7) + 1],
  })
  async function add(key: string | null, times: Times) {
    const window = windowAt(times)
    if (!key) editing = { block: null, window }
    else if (await agree(key)) {
      const next = insert(windowsOf(key), window)
      if (await fits(key, next)) await store({ [key]: next })
    }
  }
  /** All hours of a list with those from the dialog. */
  function withHours(key: string, window: S['Window']): S['Window'][] {
    const block = editing?.block
    const own = windowsOf(key)
    const rest = block?.item.key === key ? own.filter((_, i) => i !== block.window) : own
    return insert(rest, window)
  }
  /** From the dialog, for all days of the window. Tells whether nobody changed their mind. */
  async function change(key: string, window: S['Window']): Promise<boolean> {
    const block = editing?.block
    if (key !== block?.item.key && !(await agree(key))) return false
    const next = withHours(key, window)
    if (!(await fits(key, next))) return false
    const old = block && windowsOf(block.item.key).filter((_, i) => i !== block.window)
    void store({ ...(block && { [block.item.key]: old! }), [key]: next })
    return true
  }
  /** What the dialog says about a playlist and its hours. */
  function about(key: string, window: S['Window']) {
    const p = playlistOf(key)
    if (!p?.tracks) return null
    const time = excess(p, withHours(key, window))
    return { seconds: p.seconds, warning: time && t('schedule.too_long', { hours: span(time) }) }
  }
</script>

{#snippet chip(e: Entry)}
  <button
    class="tag max-w-full gap-1.5 border border-line py-1! text-ink! enabled:hover:bg-line"
    disabled={!manager}
    onclick={() => open(e.key)}
  >
    <span class="size-2 shrink-0 rounded-full" style:background={e.color}></span>
    <span class="truncate">{e.name}</span>
    <span class="num truncate font-normal text-soft">
      {e.warning ?? (spot(e) ? e.note : e.soft ? t('schedule.rotation') : '')}
    </span>
  </button>
{/snippet}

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

<section class="panel overflow-hidden" aria-label={t('nav.schedule')}>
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
    {#if before}
      <button class="btn" onclick={undo}><Undo2 size={16} />{t('schedule.undo')}</button>
    {/if}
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
    <div class="flex flex-wrap gap-x-7 gap-y-2 border-b border-line px-4 py-2.5 text-sm">
      <div class="flex flex-wrap items-center gap-2">
        <span class="flex items-center gap-1.5 text-soft">
          <Repeat size={14} />{t('schedule.base')}
        </span>
        {#each always as e (e.key)}{@render chip(e)}{/each}
        {#if silent}
          <span class="flex items-center gap-1.5 text-warn">
            <TriangleAlert size={14} class="shrink-0" />{t(
              always.length ? 'schedule.silence_some' : 'schedule.silence',
            )}
          </span>
        {/if}
      </div>
      {#if spots.length}
        <div class="flex flex-wrap items-center gap-2">
          <span class="flex items-center gap-1.5 text-soft">
            <Megaphone size={14} />{t('schedule.spots')}
          </span>
          {#each spots as e (e.key)}{@render chip(e)}{/each}
        </div>
      {/if}
      {#if station.settings.dsp_schedule?.length}
        <div class="flex flex-wrap items-center gap-2">
          <span class="flex items-center gap-1.5 text-soft">
            <AudioLines size={14} />{t('nav.sound')}
          </span>
          {#each station.settings.dsp_schedule as x, i (i)}
            <button
              class="tag gap-1.5 border border-line py-1! text-ink! enabled:hover:bg-line"
              disabled={!manager}
              onclick={() => route.go(`/s/${id}/settings`)}
            >
              {presetName(presets.find((p) => p.id === x.preset)?.name ?? x.preset)}
              <span class="num font-normal text-soft">{hours([x.window])}</span>
            </button>
          {/each}
        </div>
      {/if}
    </div>
    <Calendar
      {days}
      list={shown}
      {lists}
      {closed}
      {now}
      edit={manager}
      onopen={(block) => (editing = { block, window: windowsOf(block.item.key)[block.window]! })}
      onlist={open}
      onadd={add}
      onplace={place}
      onassign={assign}
    />
  {/if}
</section>
<p class="hint max-w-prose">{t('schedule.help')}</p>

{#if choice}
  {const c = $derived(choice)}
  <div class="fixed inset-0 z-40" role="presentation" onclick={() => c.answer(null)}></div>
  <div
    class="fixed z-50 grid w-60 gap-1 rounded-xl border border-line bg-panel p-1.5 shadow-float"
    role="menu"
    style:left="{Math.min(c.at.x, innerWidth - 256)}px"
    style:top="{Math.min(c.at.y + 8, innerHeight - 120)}px"
  >
    <!-- svelte-ignore a11y_autofocus -->
    <button class="btn justify-start!" role="menuitem" autofocus onclick={() => c.answer(true)}>
      {t('schedule.all_days')}
    </button>
    <button class="btn justify-start!" role="menuitem" onclick={() => c.answer(false)}>
      {t('schedule.one_day', { day: c.day })}
    </button>
  </div>
{/if}
<svelte:window onkeydown={(e) => e.key === 'Escape' && choice?.answer(null)} />

{#if editing}
  {const e = $derived(editing)}
  <BlockDialog
    current={e.block?.item.key ?? null}
    window={e.window}
    {lists}
    onclose={() => (editing = null)}
    onsave={change}
    {about}
    onremove={() =>
      e.block && store({ [e.block.item.key]: remove(windowsOf(e.block.item.key), e.block, true) })}
    onedit={open}
    onnew={(window) => (start = window)}
  />
{/if}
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

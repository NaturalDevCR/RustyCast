<script lang="ts">
  import { Plus } from '@lucide/svelte'
  import { api, ok, type S } from '../lib/api'
  import { lang, presetName, t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { route } from '../lib/route.svelte'
  import { attempt } from '../lib/toast.svelte'
  import { lanes, parts, type Part } from '../lib/week'
  import { kindText } from '../ui/kind'
  import { colorOf } from '../ui/state'
  import ClockwheelDialog from './ClockwheelDialog.svelte'
  import PlaylistDialog from './PlaylistDialog.svelte'

  let { id }: { id: number } = $props()
  const params = $derived({ path: { station: id } })
  const manager = $derived(live.can('manager'))

  let playlists = $state.raw<S['Playlist'][]>([])
  let wheels = $state.raw<S['Clockwheel'][]>([])
  let station = $state.raw<S['Station'] | null>(null)
  let presets = $state.raw<S['PresetInfo'][]>([])
  let playlist = $state.raw<S['Playlist'] | 'new' | null>(null)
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

  type Block = Part & { name: string; note: string; color: string; open: () => void }

  const blocks = $derived.by(() => {
    const list: Block[] = []
    const add = (
      windows: S['Window'][] | undefined,
      name: string,
      note: string,
      color: string,
      open: () => void,
    ) => {
      for (const w of windows ?? []) {
        const season = [w.first_date, w.last_date].some(Boolean)
          ? ` ${w.first_date ?? ''}…${w.last_date ?? ''}`
          : ''
        for (const p of parts(w)) list.push({ ...p, name, note: note + season, color, open })
      }
    }
    for (const p of playlists) {
      if (p.enabled)
        add(p.settings.windows, p.name, kindText(p.settings.kind), colorOf(p), () => (playlist = p))
    }
    for (const w of wheels) {
      if (w.enabled) add(w.settings.windows, w.name, t('clockwheel'), colorOf(w), () => (wheel = w))
    }
    const settings = () => route.go(`/s/${id}/settings`)
    add(station?.settings.closed, t('state.closed'), '', 'var(--soft)', settings)
    return lanes(list)
  })
  const sound = $derived(
    lanes(
      (station?.settings.dsp_schedule ?? []).flatMap((slot) =>
        parts(slot.window).map((p) => ({
          ...p,
          name: presetName(presets.find((x) => x.id === slot.preset)?.name ?? slot.preset),
        })),
      ),
    ),
  )
  const always = $derived([
    ...playlists
      .filter((p) => p.enabled && !p.settings.windows?.length && p.settings.kind?.type !== 'manual')
      .map((p) => ({
        id: `p${p.id}`,
        name: p.name,
        note: kindText(p.settings.kind),
        color: colorOf(p),
        open: () => (playlist = p),
      })),
    ...wheels
      .filter((w) => w.enabled && !w.settings.windows?.length)
      .map((w) => ({
        id: `w${w.id}`,
        name: w.name,
        note: t('clockwheel'),
        color: colorOf(w),
        open: () => (wheel = w),
      })),
  ])

  // 1 January 2024 was a Monday.
  const days = $derived(
    Array.from({ length: 7 }, (_, d) =>
      new Date(2024, 0, d + 1).toLocaleDateString(lang.code, { weekday: 'short' }),
    ),
  )
  const local = $derived.by(() => {
    const zone = station?.settings.timezone || undefined
    const date = new Date(new Date(live.now).toLocaleString('en-US', { timeZone: zone }))
    return { day: (date.getDay() + 6) % 7, minute: date.getHours() * 60 + date.getMinutes() }
  })
  const clock = (m: number) =>
    `${String(Math.floor(m / 60) % 24).padStart(2, '0')}:${String(m % 60).padStart(2, '0')}`
</script>

<header class="flex flex-wrap items-center justify-between gap-3">
  <h1>{t('nav.schedule')}</h1>
  {#if manager}
    <div class="flex flex-wrap gap-2">
      <button class="btn" onclick={() => (wheel = 'new')}>
        <Plus size={18} />{t('clockwheel.new')}
      </button>
      <button class="btn btn-primary" onclick={() => (playlist = 'new')}>
        <Plus size={18} />{t('schedule.new')}
      </button>
    </div>
  {/if}
</header>

{#if always.length}
  <section class="flex flex-wrap items-center gap-2">
    <h2 class="label font-sans!">{t('schedule.always')}</h2>
    {#each always as a (a.id)}
      <button class="btn" onclick={a.open} disabled={!manager}>
        <span class="size-3 rounded-full" style:background={a.color}></span>{a.name}
        <span class="hint">{a.note}</span>
      </button>
    {/each}
  </section>
{/if}

<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<div class="panel overflow-x-auto" tabindex="0" role="region" aria-label={t('nav.schedule')}>
  <div class="min-w-[46rem]">
    <div class="grid grid-cols-[3.25rem_repeat(7,minmax(0,1fr))] border-b border-line">
      <span></span>
      {#each days as day, d (d)}
        <span
          class="border-l border-line px-2 py-1.5 font-medium capitalize {local.day === d
            ? 'text-accent'
            : ''}"
        >
          {day}
        </span>
      {/each}
    </div>
    <div class="relative grid h-[48rem] grid-cols-[3.25rem_repeat(7,minmax(0,1fr))]">
      <div class="relative">
        {#each Array.from({ length: 12 }, (_, i) => i * 2) as h (h)}
          <span
            class="num absolute right-2 text-xs text-soft {h ? '-translate-y-1/2' : 'pt-0.5'}"
            style:top="{(h / 24) * 100}%"
          >
            {clock(h * 60)}
          </span>
        {/each}
      </div>
      {#each days as _, d (d)}
        <div
          class="relative border-l border-line"
          style:background-image="linear-gradient(var(--line) 1px, transparent 1px)"
          style:background-size="100% calc(100% / 12)"
        >
          {#each sound.filter((b) => b.day === d) as b, i (i)}
            <a
              href="/s/{id}/settings"
              class="absolute right-0 w-2 border-l-2 border-dashed border-ink"
              title="{t('nav.sound')}: {b.name}, {clock(b.from)}–{clock(b.to)}"
              aria-label="{t('nav.sound')}: {b.name}, {clock(b.from)}–{clock(b.to)}"
              style:top="{(b.from / 1440) * 100}%"
              style:height="{((b.to - b.from) / 1440) * 100}%"
            ></a>
          {/each}
          {#each blocks.filter((b) => b.day === d) as b, i (i)}
            <button
              class="absolute flex flex-col overflow-hidden rounded border border-l-4 bg-raised px-1 text-left text-xs leading-tight"
              style:border-color={b.color}
              style:top="calc({(b.from / 1440) * 100}% + 1px)"
              style:height="calc({((b.to - b.from) / 1440) * 100}% - 2px)"
              style:left="calc({(b.lane / b.lanes) * 92}% + 2px)"
              style:width="calc({92 / b.lanes}% - 2px)"
              title="{b.name}, {clock(b.from)}–{clock(b.to)} {b.note}"
              disabled={!manager}
              onclick={b.open}
            >
              <span class="font-semibold">{b.name}</span>
              <span class="num text-soft">{clock(b.from)}–{clock(b.to)}</span>
            </button>
          {/each}
          {#if local.day === d}
            <div
              class="pointer-events-none absolute inset-x-0 h-0.5 bg-accent"
              style:top="{(local.minute / 1440) * 100}%"
            ></div>
          {/if}
        </div>
      {/each}
    </div>
  </div>
</div>
<p class="hint">{t('schedule.help')}</p>

{#if playlist}
  <PlaylistDialog
    station={id}
    playlist={playlist === 'new' ? undefined : playlist}
    scheduled
    onclose={() => (playlist = null)}
    onsaved={(p) => (playlist === 'new' && p ? route.go(`/s/${id}/playlists/${p.id}`) : load())}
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

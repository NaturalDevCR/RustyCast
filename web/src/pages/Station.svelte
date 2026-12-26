<script lang="ts">
  import {
    ExternalLink,
    Headphones,
    ListPlus,
    Pause,
    Play,
    QrCode,
    Repeat,
    SkipForward,
    Square,
    Trash2,
    Volume2,
  } from '@lucide/svelte'
  import { renderSVG } from 'uqr'
  import { api, ok, type S } from '../lib/api'
  import { monitor } from '../lib/audio.svelte'
  import { clock, time } from '../lib/format'
  import { presetName, t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Copy from '../ui/Copy.svelte'
  import Cover from '../ui/Cover.svelte'
  import Dialog from '../ui/Dialog.svelte'
  import Empty from '../ui/Empty.svelte'
  import { sourceText } from '../ui/state'
  import StateDot from '../ui/StateDot.svelte'
  import Strip from '../ui/Strip.svelte'
  import TrackPicker from '../ui/TrackPicker.svelte'

  let { id }: { id: number } = $props()
  const s = $derived(live.stations.get(id)!)
  const params = $derived({ path: { station: id } })
  const operator = $derived(live.can('operator'))

  let upcoming = $state.raw<S['UpcomingTrack'][]>([])
  let presets = $state.raw<S['PresetInfo'][]>([])
  let playlists = $state.raw<S['Playlist'][]>([])
  let zone = $state('')
  let picking = $state(false)
  let qr = $state(false)
  let minutes = $state(0)

  $effect(() => {
    void live.queues.get(id)
    ok(api.GET('/api/v1/stations/{station}/queue', { params }))
      .then((list) => (upcoming = list))
      .catch(() => {})
  })
  $effect(() => {
    ok(api.GET('/api/v1/presets')).then((x) => (presets = x), console.error)
    ok(api.GET('/api/v1/stations/{station}/playlists', { params })).then(
      (x) => (playlists = x),
      console.error,
    )
    ok(api.GET('/api/v1/stations/{station}/settings', { params })).then(
      (x) => (zone = x.settings.timezone ?? ''),
      console.error,
    )
  })

  const absolute = (url: string) => (url.startsWith('/') ? location.origin + url : url)
  const skip = () => attempt(() => ok(api.POST('/api/v1/stations/{station}/skip', { params })))
  const pause = () =>
    attempt(() =>
      ok(
        s.paused
          ? api.POST('/api/v1/stations/{station}/resume', { params })
          : api.POST('/api/v1/stations/{station}/pause', { params }),
      ),
    )
  const setVolume = (volume: number) =>
    attempt(() => ok(api.PUT('/api/v1/stations/{station}/volume', { params, body: { volume } })))
  const setPreset = (preset: string) =>
    attempt(() =>
      ok(api.POST('/api/v1/stations/{station}/dsp/preset', { params, body: { preset } })),
    )
  const setManual = (playlist: number) =>
    attempt(() =>
      ok(
        playlist
          ? api.PUT('/api/v1/stations/{station}/manual', {
              params,
              body: { playlist, minutes: minutes || null },
            })
          : api.DELETE('/api/v1/stations/{station}/manual', { params }),
      ),
    )

  async function add(track: S['Track'], first: boolean) {
    const body = { track: track.id, first }
    await attempt(
      () => ok(api.POST('/api/v1/stations/{station}/queue', { params, body })),
      t('queue.added', { title: track.title }),
    )
  }

  function remove(u: S['UpcomingTrack']) {
    const station = id
    return attempt(async () => {
      if (u.source.type === 'queue') {
        const path = { station, item: u.source.item }
        await ok(api.DELETE('/api/v1/stations/{station}/queue/{item}', { params: { path } }))
      } else if (u.source.type === 'request') {
        const path = { station, request: u.source.request }
        await ok(
          api.POST('/api/v1/stations/{station}/requests/{request}/reject', { params: { path } }),
        )
      } else {
        const body = { track: u.track }
        await ok(api.POST('/api/v1/stations/{station}/queue/exclude', { params, body }))
      }
    })
  }

  const at = $derived(live.position(id))
</script>

<header class="flex flex-wrap items-center gap-x-4 gap-y-1">
  <h1>{s.name}</h1>
  <StateDot station={s} text />
  <a href="/s/{id}/access" class="num flex items-center gap-1.5 text-sm text-soft hover:text-ink">
    <Headphones size={16} aria-hidden="true" />{t('listeners.n', { n: s.listeners })}
  </a>
</header>

<Strip station={s} {upcoming} timeZone={zone} />

<div class="grid items-start gap-5 xl:grid-cols-[minmax(0,1fr)_21rem]">
  <div class="grid min-w-0 gap-5">
    <section class="flex flex-wrap items-center gap-4" aria-label={t('now_playing')}>
      <Cover src={s.now?.artwork} size="size-20" />
      <div class="min-w-0 grow basis-52">
        <div class="font-head text-2xl leading-tight font-semibold text-balance">
          {s.now?.title ?? '–'}
        </div>
        <div class="text-soft">{s.now?.artist}</div>
        {#if s.now}
          <div class="num mt-1 flex flex-wrap items-center gap-2 text-sm text-soft">
            {clock(at)} / {clock(s.now.duration)}
            <span class="tag">{sourceText(s.now.source, s.now.playlist)}</span>
          </div>
        {/if}
      </div>
      <div class="flex gap-2">
        <button
          class="btn"
          onclick={() => monitor.toggleStation(s)}
          disabled={!s.enabled}
          aria-pressed={monitor.station === id}
        >
          {#if monitor.station === id}<Square size={18} />{:else}<Headphones size={18} />{/if}
          {t('listen')}
        </button>
        {#if operator}
          <button class="btn" onclick={pause} disabled={!s.enabled}>
            {#if s.paused}<Play size={18} />{t('resume')}{:else}<Pause size={18} />{t('pause')}{/if}
          </button>
          <button class="btn btn-primary" onclick={skip} disabled={s.state !== 'playing'}>
            <SkipForward size={18} />{t('skip')}
          </button>
        {/if}
      </div>
    </section>

    <section class="panel">
      <div class="flex items-center justify-between gap-3 px-4 py-2.5">
        <h2>{t('queue')}</h2>
        {#if operator}
          <button class="btn" onclick={() => (picking = true)}>
            <ListPlus size={18} />{t('queue.add')}
          </button>
        {/if}
      </div>
      <ol>
        {#each upcoming as u, i (`${i}-${u.track}`)}
          <li class="flex items-center gap-3 border-t border-line px-4 py-1.5">
            <span class="num w-12 shrink-0 text-sm text-soft">{time(u.at, zone)}</span>
            <div class="min-w-0 grow">
              <span class="block truncate font-medium">{u.title}</span>
              <span class="hint block truncate">{u.artist || (u.jingle ? t('jingle') : '')}</span>
            </div>
            {#if u.relaxed !== 'nothing'}
              <span class="text-warn" title="{t('relaxed')}. {t('relaxed.help')}">
                <Repeat size={16} aria-hidden="true" /><span class="sr-only">{t('relaxed')}</span>
              </span>
            {/if}
            <span class="tag max-w-32 truncate max-sm:hidden">
              {sourceText(u.source, u.playlist)}
            </span>
            <span class="num hint">{clock(u.seconds)}</span>
            {#if operator}
              <button
                class="icon-btn"
                onclick={() => remove(u)}
                title={t('queue.remove')}
                aria-label="{t('queue.remove')}: {u.title}"
              >
                <Trash2 size={18} />
              </button>
            {/if}
          </li>
        {:else}
          <li class="border-t border-line">
            <Empty text={t('queue.empty')}>
              {#if live.can('manager')}
                <a class="btn" href="/s/{id}/playlists">{t('nav.playlists')}</a>
              {/if}
            </Empty>
          </li>
        {/each}
      </ol>
    </section>
  </div>

  <div class="grid gap-5">
    <section class="panel grid gap-4 p-4">
      <div class="grid gap-1">
        <label class="label flex items-center gap-2" for="volume">
          <Volume2 size={16} />{t('volume')}
          <span class="num ml-auto">{Math.round(s.volume * 100)} %</span>
        </label>
        <input
          id="volume"
          type="range"
          min="0"
          max="1"
          step="0.01"
          value={s.volume}
          disabled={!operator}
          onchange={(e) => setVolume(e.currentTarget.valueAsNumber)}
        />
      </div>
      <label class="grid gap-1">
        <span class="label">{t('nav.sound')}</span>
        <select
          class="input"
          disabled={!operator}
          value={presets.find((p) => p.name === s.preset)?.id ?? ''}
          onchange={(e) => setPreset(e.currentTarget.value)}
        >
          {#if !s.preset}<option value="" disabled>{t('sound.custom')}</option>{/if}
          {#each presets as p (p.id)}<option value={p.id}>{presetName(p.name)}</option>{/each}
        </select>
      </label>
      <div class="grid gap-1">
        <label class="label" for="manual">{t('manual')}</label>
        <select
          id="manual"
          class="input"
          disabled={!operator}
          value={s.manual?.playlist ?? 0}
          onchange={(e) => setManual(Number(e.currentTarget.value))}
        >
          <option value={0}>{t('manual.program')}</option>
          {#each playlists.filter((p) => p.enabled && p.tracks) as p (p.id)}
            <option value={p.id}>{p.name}</option>
          {/each}
        </select>
        {#if operator && !s.manual}
          <select class="input" bind:value={minutes} aria-label={t('manual.until')}>
            <option value={0}>{t('manual.forever')}</option>
            {#each [30, 60, 120, 240, 480] as m (m)}
              <option value={m}>{m < 60 ? `${m} min` : `${m / 60} h`}</option>
            {/each}
          </select>
        {:else if s.manual?.until}
          <span class="hint">{t('manual.ends', { time: time(s.manual.until, zone) })}</span>
        {/if}
      </div>
    </section>

    <section class="panel grid gap-3 p-4">
      <h2>{t('addresses')}</h2>
      {#each s.streams as stream (stream.output)}
        <div class="grid gap-1">
          <span class="label">
            {stream.format.toUpperCase()}
            {stream.bitrate ? `${stream.bitrate} kbit/s` : ''}
          </span>
          <Copy value={absolute(stream.url)} label={stream.output} />
        </div>
      {/each}
      {#if s.hls}
        <div class="grid gap-1">
          <span class="label">{t('address.hls')}</span>
          <Copy value={absolute(s.hls)} label="HLS" />
        </div>
      {/if}
      {#if s.page}
        <div class="flex flex-wrap gap-2">
          <a class="btn" href={s.page} target="_blank">
            <ExternalLink size={18} />{t('address.page')}
          </a>
          <button class="btn" onclick={() => (qr = true)}><QrCode size={18} />QR</button>
        </div>
      {/if}
    </section>
  </div>
</div>

{#if picking}
  <TrackPicker title={t('queue.add')} onclose={() => (picking = false)} onpick={add} first />
{/if}
{#if qr && s.page}
  {const url = $derived(absolute(s.page))}
  <Dialog title={t('address.page')} onclose={() => (qr = false)}>
    <div class="mx-auto w-full max-w-72 rounded-lg bg-white p-2">
      {@html renderSVG(url)}
    </div>
    <Copy value={url} label={t('address.page')} />
    <p class="hint">{t('address.qr_hint')}</p>
  </Dialog>
{/if}

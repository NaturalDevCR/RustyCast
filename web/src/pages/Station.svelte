<script lang="ts">
  import {
    AudioWaveform,
    ExternalLink,
    Headphones,
    ListPlus,
    Palette,
    Pause,
    Play,
    QrCode,
    Repeat,
    Settings2,
    SkipForward,
    Square,
    Trash2,
    Volume2,
  } from '@lucide/svelte'
  import { onDestroy } from 'svelte'
  import { renderSVG } from 'uqr'
  import { api, ok, type S } from '../lib/api'
  import { monitor } from '../lib/audio.svelte'
  import { clock, time } from '../lib/format'
  import { lang, presetName, t } from '../lib/i18n.svelte'
  import { keyName } from '../lib/keys'
  import { selectionText, transitionText } from '../lib/transition'
  import { live } from '../lib/live.svelte'
  import { attempt } from '../lib/toast.svelte'
  import { votes } from '../lib/votes.svelte'
  import { ask } from '../ui/ask.svelte'
  import Ambient from '../ui/Ambient.svelte'
  import Copy from '../ui/Copy.svelte'
  import Cover from '../ui/Cover.svelte'
  import Dialog from '../ui/Dialog.svelte'
  import Empty from '../ui/Empty.svelte'
  import SongValues from '../ui/SongValues.svelte'
  import Range from '../ui/Range.svelte'
  import { sourceText, stateText } from '../ui/state'
  import Strip from '../ui/Strip.svelte'
  import Thumbs from '../ui/Thumbs.svelte'
  import TrackPicker from '../ui/TrackPicker.svelte'

  let { id }: { id: number } = $props()
  const s = $derived(live.stations.get(id)!)
  const stats = $derived(s.beat_stats ?? {})
  const total = $derived(Object.values(stats).reduce((sum, n) => sum + n, 0))
  const matched = $derived((stats.aligned ?? 0) + (stats.shared_tempo ?? 0))
  const params = $derived({ path: { station: id } })
  onDestroy(() => monitor.stopPreview())
  const operator = $derived(live.can('operator'))

  let upcoming = $state.raw<S['UpcomingTrack'][]>([])
  const previewKey = (u: S['UpcomingTrack'], i: number) =>
    `${i}-${u.track}-${u.preview?.from_track}`
  // The station may advance during an audition. Keep its stop control available.
  const detached = $derived(
    monitor.preview && !upcoming.some((u, i) => u.preview && previewKey(u, i) === monitor.preview),
  )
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
    void live.presetsVersion
    ok(api.GET('/api/v1/presets')).then((x) => (presets = x), console.error)
  })
  $effect(() => {
    void live.playlists.get(id)
    ok(api.GET('/api/v1/stations/{station}/playlists', { params })).then(
      (x) => (playlists = x),
      console.error,
    )
  })
  $effect(() => {
    ok(api.GET('/api/v1/stations/{station}/settings', { params })).then(
      (x) => (zone = x.settings.timezone ?? ''),
      console.error,
    )
  })

  $effect(() => {
    votes.load()
  })

  const absolute = (url: string) => (url.startsWith('/') ? location.origin + url : url)
  const skip = () => attempt(() => ok(api.POST('/api/v1/stations/{station}/skip', { params })))
  async function pause() {
    if (s.paused) {
      return attempt(() => ok(api.POST('/api/v1/stations/{station}/resume', { params })))
    }
    if (!(await ask(t('station.pause_ask', { name: s.name }), t('pause')))) return
    await attempt(() => ok(api.POST('/api/v1/stations/{station}/pause', { params })))
  }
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

  const setMood = (mood: string) =>
    attempt(() =>
      ok(
        mood
          ? api.PUT('/api/v1/stations/{station}/mood', { params, body: { mood } })
          : api.DELETE('/api/v1/stations/{station}/mood', { params }),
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
  const seed = $derived(s.now ? s.now.artist || s.now.title : s.name)
</script>

<section class="panel overflow-hidden" aria-label={t('now_playing')}>
  <Ambient src={s.now?.artwork} {seed} class="grid gap-6 p-5 sm:p-7">
    <div class="flex flex-wrap items-center gap-x-7 gap-y-5">
      <Cover
        src={s.now?.artwork}
        {seed}
        size="size-28 sm:size-44"
        round="rounded-xl shadow-[0_14px_36px_-10px_rgb(0_0_0/0.5)]"
      />
      <div class="grid min-w-0 grow basis-72 gap-4">
        <div class="min-w-0">
          {#if s.now}
            <span class="text-sm font-medium text-soft">
              {sourceText(s.now.source, s.now.playlist)}
            </span>
          {/if}
          <h1 class="line-clamp-2 pb-0.5 text-3xl! sm:text-4xl!">
            {s.now?.title ?? stateText(s)}
          </h1>
          <p class="truncate text-lg text-soft">{s.now?.artist}</p>
          {#if s.now}<SongValues
              song={s.now}
              class="mt-1 block text-sm font-medium text-soft"
            />{/if}
        </div>
        <div>
          <div class="h-1.5 overflow-hidden rounded-full bg-ink/12">
            <div
              class="h-full rounded-full bg-ink"
              style:width="{s.now?.duration ? (at / s.now.duration) * 100 : 0}%"
            ></div>
          </div>
          <div class="num mt-1.5 flex justify-between text-sm text-soft">
            <span>{s.now ? clock(at) : '–'}</span><span>{clock(s.now?.duration)}</span>
          </div>
        </div>
        <div class="flex flex-wrap items-center gap-x-3 gap-y-2">
          {#if operator}
            <button
              class="play-btn size-12"
              onclick={pause}
              disabled={!s.enabled}
              title={t(s.paused ? 'resume' : 'pause')}
              aria-label={t(s.paused ? 'resume' : 'pause')}
            >
              {#if s.paused}<Play size={22} fill="currentColor" />{:else}<Pause
                  size={22}
                  fill="currentColor"
                />{/if}
            </button>
            <button
              class="icon-btn size-11! rounded-full! text-ink"
              onclick={skip}
              disabled={s.state !== 'playing'}
              title={t('skip')}
              aria-label={t('skip')}
            >
              <SkipForward size={22} fill="currentColor" />
            </button>
          {/if}
          <button
            class="btn rounded-full! bg-panel/70!"
            onclick={() => monitor.toggleStation(s)}
            disabled={!s.enabled}
            aria-pressed={monitor.station === id}
          >
            {#if monitor.station === id}
              <Square size={14} fill="currentColor" />{t('listen.stop')}
            {:else}<Headphones size={16} />{t('listen')}{/if}
          </button>
          {#if operator && s.now && !s.now.jingle}
            {const track = $derived(s.now.track)}
            <Thumbs
              big
              vote={votes.mine.get(track)}
              onvote={(v) => votes.rate(track, v)}
              song={s.now.title}
            />
          {/if}
          <label class="ml-auto flex w-52 items-center gap-2.5" title={t('volume')}>
            <Volume2 size={18} class="shrink-0 text-soft" aria-hidden="true" />
            <span class="sr-only">{t('volume')}</span>
            <Range
              step={0.01}
              value={s.volume}
              disabled={!operator}
              onchange={(e) => setVolume(e.currentTarget.valueAsNumber)}
            />
            <span class="num w-11 shrink-0 text-right text-sm whitespace-nowrap text-soft">
              {Math.round(s.volume * 100)} %
            </span>
          </label>
        </div>
      </div>
    </div>
  </Ambient>
  <Strip station={s} {upcoming} timeZone={zone} />
</section>

<div class="grid grid-cols-1 items-start gap-6 xl:grid-cols-[minmax(0,1fr)_21rem]">
  <div class="grid min-w-0 gap-6">
    <section class="panel">
      <div class="flex items-center justify-between gap-3 px-5 py-3">
        <h2>{t('queue')}</h2>
        <div class="flex flex-wrap justify-end gap-2">
          {#if detached}
            <button class="btn btn-quiet" onclick={() => monitor.stopPreview()}>
              <Square size={16} />{t('entry.stop')}
            </button>
          {/if}
          {#if live.can('manager')}
            <a class="btn btn-quiet" href="/s/{id}/settings" title={t('queue.auto_dj_hint')}>
              <Settings2 size={18} />{t('queue.auto_dj')}
            </a>
          {/if}
          {#if operator}
            <button class="btn" onclick={() => (picking = true)}>
              <ListPlus size={18} />{t('queue.add')}
            </button>
          {/if}
        </div>
      </div>
      {#if total > 0}
        <details class="border-t border-line px-5 py-3 text-sm">
          <summary class="cursor-pointer font-medium">
            {t('beat_match.stats', { matched, total })} · {Math.round((100 * matched) / total)} %
          </summary>
          <p class="hint mt-2">{t('beat_match.session')}</p>
          <dl class="mt-2 grid gap-1">
            {#each Object.entries(stats).sort((a, b) => b[1] - a[1]) as [outcome, n] (outcome)}
              <div class="flex justify-between gap-2">
                <dt>{t(`beat_match.${outcome as S['BeatOutcome']}`)}</dt>
                <dd class="num shrink-0">{n} · {Math.round((100 * n) / total)} %</dd>
              </div>
            {/each}
          </dl>
        </details>
      {/if}
      <ol>
        {#each upcoming as u, i (`${i}-${u.track}`)}
          <li class="group flex items-center gap-3 border-t border-line px-5 py-2">
            <span class="num w-11 shrink-0 text-sm text-soft">{time(u.at, zone)}</span>
            <Cover src={u.artwork} seed={u.artist || u.title} size="size-10" />
            <div class="min-w-0 grow">
              <span class="block truncate font-medium">{u.title}</span>
              <span class="hint block truncate">{u.artist || (u.jingle ? t('jingle') : '')}</span>
              <span class="block text-xs leading-relaxed text-soft">
                {selectionText(u.reason, u.selection, t)}
              </span>
              {#if u.preview}
                <span class="block text-xs leading-relaxed text-accent">
                  {transitionText(u.preview, u.beat_match, t)}
                </span>
              {:else if i > 0 || u.jingle}
                <span class="block text-xs text-soft">{t('dj.no_mix')}</span>
              {/if}
              {#if u.beat_outcome && !u.beat_match}
                <span class="block text-xs text-soft">{t(`beat_match.${u.beat_outcome}`)}</span>
              {/if}
              {#if u.entry}
                <span class="block text-xs text-accent">
                  {t('entry.at', { section: t(`entry.${u.entry}`), time: clock(u.cue_in) })}
                  {#if u.transition_confidence != null}
                    · {t('entry.transition', { p: Math.round(u.transition_confidence * 100) })}{/if}
                </span>
              {/if}
            </div>
            {#if u.preview}
              {const key = $derived(previewKey(u, i))}
              {const active = $derived(monitor.preview === key)}
              {const label = $derived(
                active ? t('entry.stop') : t('entry.preview', { title: u.title }),
              )}
              <button
                class="icon-btn"
                title={label}
                aria-label={label}
                aria-pressed={active}
                onclick={() => monitor.togglePreview(key, u)}
              >
                {#if active}<Square size={16} />{:else}<Headphones size={16} />{/if}
              </button>
            {/if}
            {#if u.relaxed !== 'nothing'}
              <span class="text-warn" title="{t('relaxed')}. {t('relaxed.help')}">
                <Repeat size={16} aria-hidden="true" /><span class="sr-only">{t('relaxed')}</span>
              </span>
            {/if}
            {#if u.beat_match}
              <span class="text-soft" title={t('beat_match.next')}>
                <AudioWaveform size={16} aria-hidden="true" />
                <span class="sr-only">{t('beat_match.next')}</span>
              </span>
            {/if}
            {#if u.bpm != null || u.key || u.energy != null}
              <span class="num hint whitespace-nowrap max-sm:hidden">
                {#if u.bpm != null}<span title={t('track.bpm')}>{Math.round(u.bpm)}</span>{/if}
                {#if u.bpm != null && u.key}·{/if}
                {#if u.key}
                  {const name = $derived(keyName(u.key, lang.code))}
                  <span title={name}>
                    {u.key}<span class="max-2xl:hidden">&nbsp;({name})</span>
                  </span>
                {/if}
                {#if u.energy != null}
                  {#if u.bpm != null || u.key}·{/if}
                  <span title={t('track.energy')}>E{Math.round(u.energy)}</span>
                {/if}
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
    <section class="panel grid gap-4 p-5">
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
      {#if s.moods.length}
        <label class="grid gap-1">
          <span class="label">{t('mood')}</span>
          <select
            class="input"
            disabled={!operator}
            value={s.mood ?? ''}
            onchange={(e) => setMood(e.currentTarget.value)}
          >
            <option value="">{t('mood.all')}</option>
            {#each s.moods as mood (mood)}<option value={mood}>{mood}</option>{/each}
          </select>
        </label>
      {/if}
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

    <section class="panel grid gap-3 p-5">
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
          {#if live.can('manager')}
            <a class="btn" href="/s/{id}/page"><Palette size={18} />{t('page.customize')}</a>
          {/if}
        </div>
      {/if}
    </section>
  </div>
</div>

{#if picking}
  <TrackPicker
    title={t('queue.add')}
    station={id}
    onclose={() => (picking = false)}
    onpick={add}
    first
  />
{/if}
{#if qr && s.page}
  {const url = $derived(absolute(s.page))}
  <Dialog title={t('address.page')} onclose={() => (qr = false)}>
    <div class="mx-auto w-full max-w-72 rounded-xl bg-white p-2">
      {@html renderSVG(url)}
    </div>
    <Copy value={url} label={t('address.page')} />
    <p class="hint">{t('address.qr_hint')}</p>
  </Dialog>
{/if}

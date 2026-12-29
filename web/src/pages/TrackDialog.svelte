<script lang="ts">
  import { Flag, ImageUp, Pause, Play, Trash2 } from '@lucide/svelte'
  import { onDestroy, untrack } from 'svelte'
  import { api, ok, send, type S } from '../lib/api'
  import { monitor } from '../lib/audio.svelte'
  import { bytes, clock } from '../lib/format'
  import { serverText, t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Cover from '../ui/Cover.svelte'
  import Dialog from '../ui/Dialog.svelte'
  import Field from '../ui/Field.svelte'
  import { outline, wave } from '../ui/waves'
  import TrackMoods from './TrackMoods.svelte'
  import TrackRhythm from './TrackRhythm.svelte'

  let {
    track: given,
    onclose,
    onsaved,
  }: { track: S['Track']; onclose: () => void; onsaved: () => void } = $props()

  let track = $state.raw(untrack(() => given))
  const params = $derived({ path: { track: track.id } })
  const manager = $derived(live.can('manager'))
  let cover = $state(0)

  const FIELDS = ['title', 'artist', 'album', 'genre', 'year'] as const
  const tagsOf = (x: S['Track']) => ({
    title: x.title,
    artist: x.artist,
    album: x.album,
    genre: x.genre,
    year: x.year ? String(x.year) : '',
  })
  let tags = $state(untrack(() => tagsOf(track)))
  let name = $state(untrack(() => track.path.split('/').at(-1)!))

  async function saveTags(e: SubmitEvent) {
    e.preventDefault()
    await attempt(async () => {
      const old = tagsOf(track)
      const body = {} as S['TagEdit']
      for (const f of FIELDS) if (tags[f] !== old[f]) body[f] = tags[f]
      if (Object.keys(body).length)
        track = await ok(api.PUT('/api/v1/tracks/{track}/tags', { params, body }))
      if (name !== track.path.split('/').at(-1))
        track = await ok(api.PUT('/api/v1/tracks/{track}/name', { params, body: { name } }))
      tags = tagsOf(track)
      onsaved()
    }, t('saved'))
  }

  const setCover = (file: File | undefined) =>
    file &&
    attempt(async () => {
      track = await send<S['Track']>('PUT', `/api/v1/tracks/${track.id}/artwork`, file)
      cover++
      onsaved()
    })
  const removeCover = () =>
    attempt(async () => {
      track = await ok(api.DELETE('/api/v1/tracks/{track}/artwork', { params }))
      cover++
      onsaved()
    })

  // Cue points
  type Mark = 'cue_in' | 'mix_at' | 'cue_out'
  const MARKS: Mark[] = ['cue_in', 'mix_at', 'cue_out']
  const length = $derived(track.duration ?? 0)
  let manual = $state(untrack(() => ({ ...track.manual })))
  let gain = $state(untrack(() => track.gain_db))
  let points = $state.raw(new Uint8Array())
  const shape = $derived(outline(points, 0, 1, 300))
  const cue = (m: Mark) => manual[m] ?? track.auto[m] ?? (m === 'cue_in' ? 0 : length)
  let box = $state<HTMLDivElement>()
  let dragging = $state<Mark | null>(null)
  wave(
    untrack(() => given.id),
    true,
  ).then((w) => (points = w?.points ?? points))

  let structure = $state.raw<S['Structure']>()
  if (untrack(() => given.analysis) === 'done') {
    api
      .GET('/api/v1/tracks/{track}/structure', { params: untrack(() => params) })
      .then(({ data }) => (structure = data))
      .catch(() => {})
  }
  let sound = $state.raw<S['SoundInfo'] | null>(null)
  // Without the file there is nothing to say about it.
  api
    .GET('/api/v1/tracks/{track}/sound', { params: untrack(() => params) })
    .then(({ data }) => (sound = data ?? null))
    .catch(() => {})

  function set(m: Mark, at: number) {
    const low = m === 'cue_in' ? 0 : cue('cue_in') + 0.1
    const high = m === 'cue_in' ? cue('cue_out') - 0.1 : m === 'mix_at' ? cue('cue_out') : length
    manual[m] = Math.round(Math.min(high, Math.max(low, at)) * 100) / 100
  }
  const at = (e: MouseEvent) => {
    const r = box!.getBoundingClientRect()
    return Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)) * length
  }

  const audio = new Audio()
  let position = $state(0)
  let playing = $state(false)
  audio.ontimeupdate = () => {
    position = audio.currentTime
    if (position >= cue('cue_out')) audio.pause()
  }
  audio.onplay = () => (playing = true)
  audio.onpause = () => (playing = false)
  onDestroy(() => {
    audio.pause()
    audio.removeAttribute('src')
  })
  function play(from: number) {
    monitor.stop()
    if (!audio.src) audio.src = `/api/v1/tracks/${track.id}/audio`
    audio.currentTime = from
    audio.play().catch(() => {})
  }

  const saveCue = () =>
    attempt(async () => {
      const body = { ...$state.snapshot(manual), gain_db: gain }
      track = await ok(api.PUT('/api/v1/tracks/{track}/cue', { params, body }))
      manual = { ...track.manual }
      wave(track.id, true)
      onsaved()
    }, t('saved'))
</script>

<Dialog title={track.title} {onclose} wide>
  <div class="grid gap-6 sm:grid-cols-[10rem_minmax(0,1fr)]">
    <div class="grid content-start gap-2">
      <Cover
        src={track.has_artwork ? `/api/v1/tracks/${track.id}/artwork?${cover}` : null}
        seed={track.artist || track.title}
        size="size-40"
      />
      {#if manager}
        <div class="flex gap-1">
          <label class="btn grow focus-within:outline-2 focus-within:outline-accent">
            <ImageUp size={18} />{t('track.cover')}
            <input
              type="file"
              accept="image/jpeg,image/png,image/webp"
              class="sr-only"
              onchange={(e) => setCover(e.currentTarget.files?.[0])}
            />
          </label>
          {#if track.has_artwork}
            <button class="icon-btn" aria-label={t('track.cover_remove')} onclick={removeCover}>
              <Trash2 size={18} />
            </button>
          {/if}
        </div>
      {/if}
      <dl class="num hint grid grid-cols-[auto_1fr] gap-x-3">
        {#if sound}
          <dt>{t('file.format')}</dt>
          <dd>{sound.format}{sound.lossless ? ` · ${t('file.lossless')}` : ''}</dd>
          {#if sound.bitrate}
            <dt>{t('file.bitrate')}</dt>
            <dd>{sound.bitrate} kbps</dd>
          {/if}
          {#if sound.sample_rate}
            <dt>{t('file.rate')}</dt>
            <dd>
              {sound.sample_rate / 1000} kHz{sound.bit_depth ? ` · ${sound.bit_depth} bit` : ''}
            </dd>
          {/if}
          {#if sound.channels}
            <dt>{t('file.channels')}</dt>
            <dd>
              {sound.channels === 1
                ? t('file.mono')
                : sound.channels === 2
                  ? t('file.stereo')
                  : sound.channels}
            </dd>
          {/if}
        {/if}
        <dt>{t('duration')}</dt>
        <dd>{clock(track.duration)}</dd>
        <dt>{t('loudness')}</dt>
        <dd>{track.lufs?.toFixed(1) ?? '–'} LUFS</dd>
        <dt>{t('track.peak')}</dt>
        <dd>{track.true_peak?.toFixed(1) ?? '–'} dBTP</dd>
        <dt>{t('size')}</dt>
        <dd>{bytes(track.size)}</dd>
      </dl>
    </div>
    <form class="grid content-start gap-3 sm:grid-cols-2" onsubmit={saveTags}>
      {#each FIELDS as f (f)}
        <Field label={t(`track.${f}`)} class={f === 'title' ? 'sm:col-span-2' : ''}>
          <input class="input" bind:value={tags[f]} disabled={!manager} required={f === 'title'} />
        </Field>
      {/each}
      <Field label={t('track.file')} hint={track.path} class="sm:col-span-2">
        <input class="input" bind:value={name} disabled={!manager} required />
      </Field>
      {#if track.error}
        <p class="rounded-md bg-warn-soft px-3 py-2 sm:col-span-2">
          {t('track.failed')}: {serverText(track.error)}
        </p>
      {/if}
      {#if manager}
        <button class="btn btn-primary justify-self-end sm:col-span-2">{t('save')}</button>
      {/if}
    </form>
  </div>

  <TrackRhythm
    {track}
    {manager}
    onsaved={(saved) => {
      track = saved
      onsaved()
    }}
  />

  <TrackMoods
    {track}
    {manager}
    onsaved={(saved) => {
      track = saved
      onsaved()
    }}
  />

  {#if length && points.length}
    <section class="grid gap-3 border-t border-line pt-4">
      <div class="flex flex-wrap items-center gap-2">
        <h3 class="grow">{t('cue')}</h3>
        <button class="btn" onclick={() => (playing ? audio.pause() : play(cue('cue_in')))}>
          {#if playing}<Pause size={18} />{t('pause')}{:else}<Play size={18} />{t('cue.start')}{/if}
        </button>
        <button
          class="btn"
          onclick={() => play(Math.max(cue('cue_in'), Math.min(cue('mix_at'), cue('cue_out')) - 8))}
        >
          <Play size={18} />{t('cue.end')}
        </button>
      </div>
      <p class="hint">{t('cue.help')}</p>
      <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
      <div
        bind:this={box}
        class="relative mb-6 h-32 touch-none rounded-md border border-line bg-raised"
        onclick={(e) => e.target === e.currentTarget && play(at(e))}
        onpointermove={(e) => dragging && set(dragging, at(e))}
        onpointerup={() => (dragging = null)}
        onpointercancel={() => (dragging = null)}
      >
        <svg
          viewBox="0 0 300 100"
          preserveAspectRatio="none"
          class="pointer-events-none absolute inset-0 h-full w-full"
          aria-hidden="true"
        >
          <path d={shape} fill="var(--soft)" opacity=".7" />
        </svg>
        <div
          class="pointer-events-none absolute inset-y-0 left-0 bg-bg opacity-75"
          style:width="{(cue('cue_in') / length) * 100}%"
        ></div>
        <div
          class="pointer-events-none absolute inset-y-0 right-0 bg-bg opacity-75"
          style:width="{(1 - cue('cue_out') / length) * 100}%"
        ></div>
        {#if position}
          <div
            class="pointer-events-none absolute inset-y-0 w-px bg-ink"
            style:left="{(position / length) * 100}%"
          ></div>
        {/if}
        {#each MARKS as m, i (m)}
          <button
            type="button"
            role="slider"
            aria-label={t(`cue.${m}`)}
            aria-valuemin={0}
            aria-valuemax={length}
            aria-valuenow={cue(m)}
            aria-valuetext={clock(cue(m))}
            disabled={!manager}
            class="absolute -bottom-6 w-6 -translate-x-1/2 cursor-ew-resize touch-none"
            style:left="{(cue(m) / length) * 100}%"
            style:top={i === 1 ? '-0.5rem' : '0'}
            onpointerdown={(e) => {
              dragging = m
              box?.setPointerCapture(e.pointerId)
            }}
            onkeydown={(e) => {
              const by = { ArrowLeft: -0.1, ArrowRight: 0.1 }[e.key]
              if (by) set(m, cue(m) + by * (e.shiftKey ? 10 : 1))
            }}
          >
            <span
              class="absolute inset-y-0 left-1/2 w-0.5 -translate-x-1/2 {i === 1
                ? 'bg-ink'
                : 'bg-accent'}"
            ></span>
            <span
              class="absolute bottom-0 left-1/2 grid size-6 -translate-x-1/2 place-items-center rounded text-xs font-semibold {i ===
              1
                ? 'bg-ink text-bg'
                : 'bg-accent text-on-accent'}"
            >
              {i + 1}
            </span>
          </button>
        {/each}
      </div>
      {#if structure?.energy.length}
        <div class="grid gap-2 rounded-lg border border-line p-3">
          <h3>{t('entry.profile')}</h3>
          <div class="relative flex h-14 items-end gap-px pb-2" aria-hidden="true">
            {#each structure.energy as e, i (i)}
              <div
                class="min-w-0 grow rounded-t-sm bg-accent/75"
                style:height="{e * 10}%"
                title="{clock(i * 4)} · E{e}"
              ></div>
            {/each}
            {#each structure.vocals as v, i (i)}
              <div
                class="absolute bottom-0 h-1 rounded bg-ink"
                style:left="{(v[0]! / length) * 100}%"
                style:width="{((Math.min(length, v[1]!) - v[0]!) / length) * 100}%"
              ></div>
            {/each}
            {#if position}
              <div
                class="absolute inset-y-0 w-px bg-ink"
                style:left="{(position / length) * 100}%"
              ></div>
            {/if}
          </div>
          <p class="hint">{t('entry.profile_hint')}</p>
          <div class="flex flex-wrap gap-2">
            {#each structure.sections as section (section.time)}
              {const label = $derived(
                t('entry.at', {
                  section: t(`entry.${section.kind}`),
                  time: clock(section.time),
                }),
              )}
              <div class="flex items-center rounded-md border border-line">
                <button
                  type="button"
                  class="btn btn-quiet"
                  disabled={section.time >= cue('cue_out')}
                  onclick={() => play(section.time)}
                >
                  <Play size={14} />{label} · E{section.energy}
                </button>
                {#if manager && section.confidence >= 0.55 && section.time + 0.1 < cue('mix_at')}
                  <button
                    type="button"
                    class="icon-btn"
                    title={t('entry.use')}
                    aria-label="{t('entry.use')} · {label}"
                    onclick={() => set('cue_in', section.time)}
                  >
                    <Flag size={14} />
                  </button>
                {/if}
              </div>
            {/each}
          </div>
        </div>
      {/if}
      <div class="grid gap-4 sm:grid-cols-4">
        {#each MARKS as m, i (m)}
          <Field label="{i + 1}. {t(`cue.${m}`)} (s)" hint={manual[m] == null ? t('cue.auto') : ''}>
            <input
              class="input num"
              type="number"
              step="0.01"
              min="0"
              max={length}
              disabled={!manager}
              value={Math.round(cue(m) * 100) / 100}
              onchange={(e) => set(m, e.currentTarget.valueAsNumber || 0)}
            />
          </Field>
        {/each}
        <Field label={t('cue.gain')}>
          <input
            class="input num"
            type="number"
            step="0.5"
            min="-24"
            max="24"
            disabled={!manager}
            bind:value={gain}
          />
        </Field>
      </div>
      {#if manager}
        <div class="flex justify-end gap-2">
          <button
            class="btn"
            onclick={() => (manual = { cue_in: null, mix_at: null, cue_out: null })}
          >
            {t('cue.reset')}
          </button>
          <button class="btn btn-primary" onclick={saveCue}>{t('cue.save')}</button>
        </div>
      {/if}
    </section>
  {/if}
</Dialog>

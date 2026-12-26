<script lang="ts">
  import { LoaderCircle, Play, Square, Volume2 } from '@lucide/svelte'
  import { api, ApiError, ok, type S } from '../lib/api'
  import { clock, song, time } from '../lib/format'
  import { errorText, lang, t } from '../lib/i18n.svelte'
  import Ambient from '../ui/Ambient.svelte'
  import Cover from '../ui/Cover.svelte'
  import Overlays from '../ui/Overlays.svelte'
  import Range from '../ui/Range.svelte'
  import Requests from './Requests.svelte'

  const slug = decodeURIComponent(location.pathname.split('/')[2] ?? '')
  const token = new URLSearchParams(location.search).get('token') ?? undefined

  let s = $state.raw<S['PublicStation'] | null>(null)
  let error = $state('')
  let received = 0
  let position = $state(0)
  let playing = $state(false)
  let waiting = $state(false)
  let volume = $state(Number(localStorage.getItem('volume') ?? 1))
  const seed = $derived(s?.now ? s.now.artist || s.now.title : (s?.name ?? ''))
  const audio = new Audio()
  const query = token ? `?token=${encodeURIComponent(token)}` : ''

  async function load() {
    try {
      const params = { path: { station: slug }, query: { token } }
      s = await ok(api.GET('/api/v1/public/{station}', { params }))
      received = Date.now()
      error = ''
      document.title = s.now ? `${song(s.now)} · ${s.name}` : s.name
    } catch (e) {
      error = e instanceof ApiError ? errorText(e) : t('error.unknown')
      if (e instanceof ApiError && e.status && e.status < 500) s = null
    }
  }
  $effect(() => {
    load()
    const poll = setInterval(() => document.hidden || load(), 5000)
    const tick = setInterval(() => {
      if (!s) return
      const moved = s.state === 'playing' ? (Date.now() - received) / 1000 : 0
      position = Math.min(s.position + moved, s.now?.duration ?? Infinity)
    }, 250)
    const shown = () => document.hidden || load()
    document.addEventListener('visibilitychange', shown)
    return () => {
      clearInterval(poll)
      clearInterval(tick)
      document.removeEventListener('visibilitychange', shown)
    }
  })

  function start() {
    if (!s) return
    // Safari handles HLS itself and keeps playing in the background better with it.
    const hls = s.hls && audio.canPlayType('application/vnd.apple.mpegurl') === 'maybe'
    const stream =
      s.streams.find((x) => x.format === 'mp3') ??
      s.streams.find((x) => audio.canPlayType(x.mime)) ??
      s.streams[0]
    const url = hls ? s.hls : stream?.url
    if (!url) return
    playing = waiting = true
    audio.volume = volume
    // The public address may be a different one than this page was opened with.
    audio.src = url.replace(/^https?:\/\/[^/]+/, '')
    audio.play().catch(stop)
  }
  function stop() {
    playing = waiting = false
    audio.pause()
    audio.removeAttribute('src')
    audio.load()
  }
  let retry: ReturnType<typeof setTimeout>
  audio.onplaying = () => (waiting = false)
  audio.onwaiting = () => (waiting = true)
  // A stream has no end: the connection was lost.
  const again = () => {
    if (!playing) return
    waiting = true
    clearTimeout(retry)
    retry = setTimeout(() => playing && start(), 2000)
  }
  audio.onended = again
  audio.onerror = again

  $effect(() => {
    const now = s?.now
    if (!('mediaSession' in navigator) || !now) return
    navigator.mediaSession.metadata = new MediaMetadata({
      title: now.title,
      artist: now.artist,
      album: s!.name,
      artwork: now.artwork ? [{ src: now.artwork }] : [],
    })
    navigator.mediaSession.setActionHandler('play', start)
    navigator.mediaSession.setActionHandler('pause', stop)
    navigator.mediaSession.setActionHandler('stop', stop)
  })
  function setVolume(v: number) {
    volume = audio.volume = v
    localStorage.setItem('volume', String(v))
  }
</script>

{#snippet page()}
  <main class="mx-auto grid min-h-dvh w-full max-w-xl content-start gap-9 px-5 py-8">
    {#if s}
      <header class="flex items-start justify-between gap-4">
        <div>
          <h1>{s.name}</h1>
          {#if s.description}<p class="text-soft">{s.description}</p>{/if}
        </div>
        <button
          class="btn btn-quiet px-2! text-soft!"
          onclick={() => lang.set(lang.code === 'es' ? 'en' : 'es')}
          aria-label={lang.code === 'es' ? 'English' : 'Español'}
        >
          {lang.code === 'es' ? 'EN' : 'ES'}
        </button>
      </header>

      <section class="grid justify-items-center gap-5 text-center" aria-label={t('now_playing')}>
        <Cover
          src={s.now?.artwork}
          {seed}
          size="size-64 sm:size-80"
          round="rounded-2xl shadow-[0_24px_60px_-16px_rgb(0_0_0/0.55)]"
        />
        <div class="min-h-20 w-full" aria-live="polite">
          <div class=" text-3xl leading-tight font-semibold tracking-tight text-balance">
            {s.now?.title ?? t(s.state === 'paused' ? 'public.paused' : 'public.silent')}
          </div>
          <div class="text-lg text-soft">{s.now?.artist}</div>
        </div>
        {#if s.now?.duration}
          <div class="grid w-full gap-1">
            <div class="h-1.5 overflow-hidden rounded-full bg-ink/12">
              <div
                class="h-full rounded-full bg-ink"
                style:width="{(position / s.now.duration) * 100}%"
              ></div>
            </div>
            <div class="num flex justify-between text-sm text-soft">
              <span>{clock(position)}</span><span>{clock(s.now.duration)}</span>
            </div>
          </div>
        {/if}
        <div class="flex w-full items-center justify-center gap-5">
          <button
            class="play-btn size-18"
            onclick={() => (playing ? stop() : start())}
            aria-label={t(playing ? 'listen.stop' : 'listen')}
          >
            {#if waiting}<LoaderCircle size={30} class="animate-spin" />
            {:else if playing}<Square size={26} fill="currentColor" />
            {:else}<Play size={30} fill="currentColor" />{/if}
          </button>
          <label class="flex w-36 items-center gap-2 text-soft">
            <Volume2 size={18} aria-hidden="true" />
            <span class="sr-only">{t('volume')}</span>
            <Range
              step={0.01}
              value={volume}
              oninput={(e) => setVolume(e.currentTarget.valueAsNumber)}
            />
          </label>
        </div>
      </section>

      {#if s.requests}<Requests {slug} {token} open={s.requests_open} />{/if}

      {#if s.recent.length}
        <section class="grid gap-2">
          <h2>{t('public.recent')}</h2>
          <ul>
            {#each s.recent as r (r.at)}
              <li class="flex gap-4 border-t border-line py-2">
                <span class="num text-soft">{time(r.at)}</span>
                <span class="min-w-0">
                  <span class="block truncate font-medium">{r.title}</span>
                  <span class="hint block truncate">{r.artist}</span>
                </span>
              </li>
            {/each}
          </ul>
        </section>
      {/if}
      <p class="hint text-center">
        <a class="underline" href="/listen/{slug}.m3u{query}">{t('public.other')}</a>
      </p>
    {:else if error}
      <p class="self-center text-center text-lg" role="alert">{error}</p>
    {/if}
  </main>
{/snippet}
{#if s}
  <Ambient src={s.now?.artwork} {seed} page class="min-h-dvh">{@render page()}</Ambient>
{:else}{@render page()}{/if}
<Overlays />

<script lang="ts">
  import { ListMusic, LoaderCircle, Play, Square, Volume2 } from '@lucide/svelte'
  import { api, ApiError, ok, type S } from '../lib/api'
  import { clock, song, time } from '../lib/format'
  import { errorText, t } from '../lib/i18n.svelte'
  import { groups, NOW, pageTheme, readable, type Block, type Design } from '../lib/page'
  import { theme } from '../lib/theme.svelte'
  import { attempt, toasts } from '../lib/toast.svelte'
  import Cover from '../ui/Cover.svelte'
  import Language from '../ui/Language.svelte'
  import Overlays from '../ui/Overlays.svelte'
  import Range from '../ui/Range.svelte'
  import Thumbs from '../ui/Thumbs.svelte'
  import Backdrop from './Backdrop.svelte'
  import Requests from './Requests.svelte'

  const slug = decodeURIComponent(location.pathname.split('/')[2] ?? '')
  const search = new URLSearchParams(location.search)
  const token = search.get('token') ?? undefined
  /** Inside the editor, which sends designs that are not saved yet. */
  const preview = search.has('preview') && parent !== window

  let s = $state.raw<S['PublicStation'] | null>(null)
  let look = $state.raw<S['PublicPage'] | null>(null)
  const design = $derived(look?.design as Design | undefined)
  let error = $state('')
  let asking = $state(false)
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
      const page = look ?? (await ok(api.GET('/api/v1/public/{station}/page', { params })))
      look ??= page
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

  $effect(() => {
    if (!preview) return
    const receive = (e: MessageEvent) => {
      if (e.origin !== location.origin || e.data?.type !== 'rustycast-design') return
      look = e.data.page
    }
    addEventListener('message', receive)
    parent.postMessage({ type: 'rustycast-ready' }, location.origin)
    return () => removeEventListener('message', receive)
  })
  $effect(() => {
    if (!design) return
    theme.force(pageTheme(design))
    const root = document.documentElement.style
    for (const [name, value] of [
      ['--accent', design.accent],
      ['--on-accent', design.accent && readable(design.accent)],
    ] as const)
      if (value) root.setProperty(name, value)
      else root.removeProperty(name)
  })
  const custom = document.head.appendChild(document.createElement('style'))
  $effect(() => {
    custom.textContent = design?.css ?? ''
  })
  // Once the page is there, for the code of the station.
  let started = false
  $effect(() => {
    if (!s || !look) return
    if (look.script && !preview && !started) {
      started = true
      const script = document.createElement('script')
      script.src = look.script
      document.body.append(script)
      script.onload = tell
    }
    tell()
  })
  const tell = () => document.dispatchEvent(new CustomEvent('rustycast', { detail: s }))

  const SIDE: Block[] = ['header', ...NOW]
  const visible = $derived(
    (design?.blocks ?? []).filter(
      (b) =>
        (b !== 'requests' || s?.requests) &&
        (b !== 'recent' || s?.recent.length) &&
        (b !== 'progress' || s?.now?.duration) &&
        (b !== 'text' || design?.text.trim()) &&
        (b !== 'links' || design?.links.length),
    ),
  )
  const columns = $derived.by(() => {
    if (design?.layout !== 'split') return [visible]
    const parts = [
      visible.filter((b) => SIDE.includes(b)),
      visible.filter((b) => !SIDE.includes(b)),
    ]
    return parts.filter((p) => p.length)
  })
  const POSITIONS = { left: 'mr-auto', center: 'mx-auto', right: 'ml-auto' }
  const SHAPES = { square: 'rounded-none', rounded: 'rounded-2xl', circle: 'rounded-full' }
  const SIZES = { small: 'size-40', medium: 'size-56', large: 'size-64 sm:size-80' }

  /** The first one that works is used. */
  const sources = $derived.by(() => {
    if (!s) return []
    const able = s.streams.filter((x) => audio.canPlayType(x.mime))
    const order = [
      ...able.filter((x) => x.format === 'mp3'),
      ...able.filter((x) => x.format !== 'mp3'),
    ]
    // On devices by Apple, HLS keeps playing in the background better. Other browsers may claim to
    // play it as well, but fail with it.
    const hls = s.hls && navigator.vendor.startsWith('Apple') ? [s.hls] : []
    // The public address may be a different one than this page was opened with.
    return [...hls, ...order.map((x) => x.url)].map((u) => u.replace(/^https?:\/\/[^/]+/, ''))
  })
  let source = 0
  let worked = false
  let retry: ReturnType<typeof setTimeout>

  function start() {
    playing = waiting = true
    worked = false
    source = 0
    connect()
  }
  function connect() {
    const url = sources[source]
    if (!url) return fail()
    audio.volume = volume
    audio.src = url
    audio.play().catch((e: DOMException) => {
      // Everything else is reported by `onerror` as well.
      if (e.name === 'NotAllowedError') stop()
    })
  }
  function stop() {
    playing = waiting = false
    clearTimeout(retry)
    audio.pause()
    audio.removeAttribute('src')
    audio.load()
  }
  function fail() {
    stop()
    toasts.show(t('public.no_sound'), true)
  }
  audio.onplaying = () => {
    waiting = false
    worked = true
  }
  audio.onwaiting = () => (waiting = true)
  // A stream has no end: the connection was lost.
  const again = () => {
    if (!playing) return
    waiting = true
    clearTimeout(retry)
    retry = setTimeout(connect, 2000)
  }
  audio.onended = again
  audio.onerror = () => {
    if (!playing) return
    if (worked) return again()
    source++
    connect()
  }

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
  let voting = $state(false)
  async function rate(vote: S['Vote'] | null) {
    const now = s?.now
    if (!s || !now || voting) return
    voting = true
    const params = { path: { station: slug }, query: { token } }
    const body = { track: now.id, vote }
    try {
      const done = await attempt(() =>
        ok(api.PUT('/api/v1/public/{station}/vote', { params, body })),
      )
      if (done && s?.now?.id === now.id) s = { ...s, vote }
    } finally {
      voting = false
    }
  }
  function setVolume(v: number) {
    volume = audio.volume = v
    localStorage.setItem('volume', String(v))
  }
</script>

{#snippet block(name: Block, s: S['PublicStation'], d: Design)}
  {#if name === 'header'}
    <header class="rc-header flex items-start justify-between gap-4">
      <div class="grid min-w-0 gap-1">
        {#if look?.logo}
          <img
            src={look.logo}
            alt={d.show_name ? '' : s.name}
            class="rc-logo mb-1 max-h-20 max-w-full object-contain object-left"
          />
        {/if}
        {#if d.show_name}<h1 class="rc-name">{s.name}</h1>{/if}
        {#if d.show_description && s.description}
          <p class="rc-description text-soft">{s.description}</p>
        {/if}
      </div>
      {#if d.show_languages}<Language class="shrink-0" />{/if}
    </header>
  {:else if name === 'cover'}
    <Cover
      src={s.now?.artwork}
      {seed}
      size={SIZES[d.cover_size]}
      round="rc-cover shadow-[0_24px_60px_-16px_rgb(0_0_0/0.55)] {SHAPES[d.cover_shape]}"
    />
  {:else if name === 'track'}
    <div class="rc-track min-h-20 w-full" aria-live="polite">
      <div class="rc-title text-3xl leading-tight font-semibold tracking-tight text-balance">
        {s.now?.title ?? t(s.state === 'paused' ? 'public.paused' : 'public.silent')}
      </div>
      <div class="rc-artist text-lg text-soft">{s.now?.artist}</div>
    </div>
  {:else if name === 'progress' && s.now?.duration}
    <div class="rc-progress grid w-full gap-1">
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
  {:else if name === 'player'}
    <div class="rc-player flex w-full flex-wrap items-center justify-center gap-5">
      <button
        class="rc-play play-btn size-18"
        onclick={() => (playing ? stop() : start())}
        aria-label={t(playing ? 'listen.stop' : 'listen')}
      >
        {#if waiting}<LoaderCircle size={30} class="animate-spin" />
        {:else if playing}<Square size={26} fill="currentColor" />
        {:else}<Play size={30} fill="currentColor" />{/if}
      </button>
      {#if s.ratings && s.now}
        <div class="rc-votes"><Thumbs big vote={s.vote} onvote={rate} /></div>
      {/if}
      {#if d.show_volume}
        <label class="rc-volume flex w-36 items-center gap-2 text-soft">
          <Volume2 size={18} aria-hidden="true" />
          <span class="sr-only">{t('volume')}</span>
          <Range
            step={0.01}
            value={volume}
            oninput={(e) => setVolume(e.currentTarget.valueAsNumber)}
          />
        </label>
      {/if}
    </div>
  {:else if name === 'requests'}
    <div class="rc-requests grid justify-items-center gap-2">
      <button
        class="btn min-h-11! rounded-full! px-6! text-base!"
        disabled={!s.requests_open}
        onclick={() => (asking = true)}
      >
        <ListMusic size={20} />{t('public.request')}
      </button>
      {#if !s.requests_open}<p class="hint">{t('error.requests_closed')}</p>{/if}
    </div>
  {:else if name === 'recent'}
    <section class="rc-recent grid gap-2">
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
  {:else if name === 'text'}
    <p class="rc-text break-words whitespace-pre-line">{d.text}</p>
  {:else if name === 'links'}
    <nav class="rc-links flex flex-wrap justify-center gap-2" aria-label={t('page.block.links')}>
      {#each d.links as link, i (i)}
        <a class="btn rounded-full!" href={link.url} target="_blank" rel="noopener">{link.label}</a>
      {/each}
    </nav>
  {:else if name === 'apps'}
    <p class="rc-apps hint text-center">
      <a class="underline" href="/listen/{slug}.m3u{query}">{t('public.other')}</a>
    </p>
  {/if}
{/snippet}

{#if s && look && design}
  {const station = $derived(s)}
  {const d = $derived(design)}
  <Backdrop background={d.background} image={look.background} artwork={s.now?.artwork} {seed}>
    <main class="grid min-h-dvh px-5 py-8 lg:px-12 {d.middle ? 'content-center' : 'content-start'}">
      <div
        class={[
          'rc-content grid w-full items-start gap-x-14 gap-y-9',
          columns.length > 1 ? 'max-w-5xl lg:grid-cols-2' : 'max-w-xl',
          POSITIONS[d.position],
          d.card && 'rounded-3xl bg-bg/75 p-6 shadow-float backdrop-blur-xl sm:p-8',
        ]}
      >
        {#each columns as column, i (i)}
          <div class="grid min-w-0 gap-9">
            {#each groups(column) as group (group[0])}
              {#if NOW.includes(group[0]!)}
                <section
                  class="rc-now grid justify-items-center gap-5 text-center"
                  aria-label={t('now_playing')}
                >
                  {#each group as name (name)}{@render block(name, station, d)}{/each}
                </section>
              {:else}{@render block(group[0]!, station, d)}{/if}
            {/each}
          </div>
        {/each}
      </div>
    </main>
  </Backdrop>
{:else if error}
  <main class="grid min-h-dvh place-items-center p-5">
    <p class="text-center text-lg" role="alert">{error}</p>
  </main>
{/if}
{#if asking}
  <Requests {slug} {token} missing={!!s?.missing} onclose={() => (asking = false)} />
{/if}
<Overlays />

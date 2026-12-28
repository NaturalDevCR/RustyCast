<script lang="ts">
  import {
    Download,
    Headphones,
    LayoutGrid,
    Library,
    LogOut,
    Menu,
    Moon,
    Plus,
    Settings2,
    Square,
    Sun,
    SunMoon,
    TriangleAlert,
  } from '@lucide/svelte'
  import { untrack, type Component } from 'svelte'
  import { api, ok } from '../lib/api'
  import { monitor } from '../lib/audio.svelte'
  import { clock, song } from '../lib/format'
  import { t, type Key } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { route } from '../lib/route.svelte'
  import { theme } from '../lib/theme.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Bars from '../ui/Bars.svelte'
  import Cover from '../ui/Cover.svelte'
  import Language from '../ui/Language.svelte'
  import { stateText } from '../ui/state'
  import Range from '../ui/Range.svelte'
  import StateDot from '../ui/StateDot.svelte'
  import Access from './Access.svelte'
  import Admin from './Admin.svelte'
  import Alerts from './Alerts.svelte'
  import Downloads from './Downloads.svelte'
  import HistoryPage from './History.svelte'
  import LibraryPage from './Library.svelte'
  import NewStation from './NewStation.svelte'
  import Overview from './Overview.svelte'
  import PublicPage from './PublicPage.svelte'
  import Playlist from './Playlist.svelte'
  import Playlists from './Playlists.svelte'
  import Requests from './Requests.svelte'
  import Schedule from './Schedule.svelte'
  import Sound from './Sound.svelte'
  import Split from './Split.svelte'
  import Splits from './Splits.svelte'
  import Station from './Station.svelte'
  import StationSettings from './StationSettings.svelte'

  let menu = $state(false)
  let creating = $state(false)

  type Role = 'viewer' | 'operator' | 'manager' | 'admin'
  const pages: Record<string, [Component<{ id: number }>, Key, Role]> = {
    '': [Station, 'nav.live', 'viewer'],
    playlists: [Playlists, 'nav.playlists', 'viewer'],
    schedule: [Schedule, 'nav.schedule', 'viewer'],
    sound: [Sound, 'nav.sound', 'viewer'],
    requests: [Requests, 'nav.requests', 'operator'],
    history: [HistoryPage, 'nav.history', 'viewer'],
    page: [PublicPage, 'nav.page', 'manager'],
    access: [Access, 'nav.access', 'operator'],
    settings: [StationSettings, 'nav.settings', 'manager'],
  }

  const where = $derived.by(() => {
    const list = route.match('/s/:id/playlists/:playlist')
    if (list) return { id: Number(list[0]), page: 'playlists', playlist: Number(list[1]) }
    const page = route.match('/s/:id/:page') ?? route.match('/s/:id')
    return page ? { id: Number(page[0]), page: page[1] ?? '', playlist: null } : null
  })
  const station = $derived(where && live.stations.get(where.id))
  const Page = $derived(where && pages[where.page]?.[0])

  $effect(() => {
    void route.path
    menu = false
  })
  $effect(() => {
    const part = station?.name ?? live.status?.name ?? 'RustyCast'
    document.title = station?.now ? `${song(station.now)} · ${part}` : part
  })

  async function logout() {
    await attempt(() => ok(api.POST('/api/v1/logout')))
    monitor.stop()
    await live.refresh()
  }

  // The page of the downloads counts by itself.
  $effect(() => {
    void [live.downloadsVersion, live.connections]
    if (!live.status?.downloads || untrack(() => route.path.startsWith('/downloads'))) return
    const query = { view: 'choice', limit: 1 } as const
    api
      .GET('/api/v1/downloads', { params: { query } })
      .then(({ data }) => data && (live.choices = data.choices))
      .catch(() => {})
  })

  $effect(() => {
    void [live.splitsVersion, live.connections]
    if (!live.can('manager')) return
    api
      .GET('/api/v1/splits')
      .then(({ data }) => data && (live.splitsWaiting = data.waiting))
      .catch(() => {})
  })
  const splitting = $derived(route.match('/splits/:id'))

  const themes = { auto: SunMoon, light: Sun, dark: Moon }
  const ThemeIcon = $derived(themes[theme.choice])
  const listening = $derived(monitor.station ? live.stations.get(monitor.station) : undefined)
</script>

{#snippet link(href: string, label: string, Icon: typeof Menu, count = 0)}
  {const here = $derived(route.path === href || (href !== '/' && route.path.startsWith(href)))}
  <a
    {href}
    aria-current={here ? 'page' : undefined}
    class="flex min-h-9 items-center gap-3 rounded-lg px-2.5 text-sm font-medium max-lg:min-h-11 {here
      ? 'bg-ink/8 text-ink'
      : 'text-soft hover:bg-ink/5 hover:text-ink'}"
  >
    <Icon size={18} aria-hidden="true" />
    {label}
    {#if count}
      <span class="num tag ml-auto" title={t('downloads.choice')}>
        {count}<span class="sr-only"> {t('downloads.choice')}</span>
      </span>
    {/if}
  </a>
{/snippet}

<div class="lg:grid lg:min-h-dvh lg:grid-cols-[16.5rem_minmax(0,1fr)]">
  <header
    class="sticky top-0 z-20 flex items-center gap-1 border-b border-line bg-bg/85 px-2 py-1 backdrop-blur-md lg:hidden"
  >
    <button
      class="icon-btn"
      aria-label={t('menu')}
      aria-expanded={menu}
      onclick={() => (menu = !menu)}
    >
      <Menu />
    </button>
    <span class="truncate text-base font-semibold tracking-tight">
      {live.status?.name}
    </span>
  </header>

  {#if menu}
    <button
      class="fixed inset-0 z-20 bg-[var(--shade)] lg:hidden"
      aria-label={t('close')}
      onclick={() => (menu = false)}
    ></button>
  {/if}
  <nav
    aria-label={t('menu')}
    class="z-30 flex w-[16.5rem] flex-col gap-0.5 overflow-y-auto border-r border-line bg-bg p-3 max-lg:fixed max-lg:inset-y-0 max-lg:left-0 lg:sticky lg:top-0 lg:h-dvh {menu
      ? ''
      : 'max-lg:hidden'}"
  >
    <a href="/" class="mb-4 flex items-center gap-2.5 px-2 pt-2">
      <img src="/icon.svg" alt="" class="size-8" />
      <span class="truncate text-lg font-semibold tracking-tight">{live.status?.name}</span>
    </a>
    {@render link('/', t('nav.overview'), LayoutGrid)}
    {@render link('/library', t('nav.library'), Library)}
    {#if live.status?.downloads}
      {@render link('/downloads', t('nav.downloads'), Download, live.choices)}
    {/if}
    {#if live.can('admin')}{@render link('/admin', t('nav.admin'), Settings2)}{/if}

    <div class="mt-5 mb-1 flex items-center justify-between pr-1 pl-2.5">
      <h2 class="label text-xs! tracking-normal!">{t('nav.stations')}</h2>
      {#if live.can('admin')}
        <button
          class="icon-btn size-7!"
          onclick={() => (creating = true)}
          aria-label={t('station.new')}
          title={t('station.new')}
        >
          <Plus size={16} />
        </button>
      {/if}
    </div>
    {#each live.list as s (s.id)}
      <a
        href="/s/{s.id}"
        aria-current={where?.id === s.id ? 'true' : undefined}
        aria-label="{s.name}, {stateText(s)}"
        class="flex items-center gap-2.5 rounded-lg p-1.5 {where?.id === s.id
          ? 'bg-ink/8'
          : 'hover:bg-ink/5'}"
      >
        <Cover
          src={s.now?.artwork}
          seed={s.now ? s.now.artist || s.now.title : s.name}
          size="size-9"
        />
        <span class="min-w-0 grow">
          <span class="block truncate text-sm font-medium">{s.name}</span>
          <span class="block truncate text-xs text-soft">
            {s.state === 'playing' && s.now ? s.now.title : stateText(s)}
          </span>
        </span>
        {#if s.state === 'playing'}<Bars class="mr-1.5 text-accent" />{/if}
      </a>
    {/each}

    <div class="mt-auto pt-4"><Language class="w-full" /></div>
    <div class="mt-2 flex items-center gap-0.5 border-t border-line pt-3">
      <span
        class="mr-1 grid size-7 shrink-0 place-items-center rounded-full bg-ink/10 text-xs font-semibold uppercase"
        aria-hidden="true"
      >
        {live.account?.name.slice(0, 1)}
      </span>
      <span class="grow truncate text-sm">{live.account?.name}</span>
      <button
        class="icon-btn"
        onclick={() =>
          theme.set(({ auto: 'light', light: 'dark', dark: 'auto' } as const)[theme.choice])}
        aria-label={t('theme')}
        title="{t('theme')}: {t(`theme.${theme.choice}`)}"
      >
        <ThemeIcon size={17} />
      </button>
      <button class="icon-btn" onclick={logout} aria-label={t('logout')} title={t('logout')}>
        <LogOut size={17} />
      </button>
    </div>
    {#if live.status}
      <p class="num px-2 pt-1 text-xs text-soft">
        RustyCast <span class="sr-only">{t('system.version')}</span>
        {live.status.version}
      </p>
    {/if}
  </nav>

  <main
    class="mx-auto grid w-full max-w-[84rem] content-start gap-6 px-4 pt-5 pb-28 sm:px-6 lg:px-8"
  >
    {#if !live.connected}
      <p class="flex items-center gap-2 rounded-lg bg-warn-soft px-4 py-2 text-sm" role="status">
        <TriangleAlert size={18} />{t('reconnecting')}
      </p>
    {/if}
    {#if where && station}
      <div class="grid min-w-0 gap-1">
        <div class="flex flex-wrap items-center gap-x-3 gap-y-1">
          <span class="text-base font-semibold tracking-tight">{station.name}</span>
          <StateDot {station} text />
          <a
            href="/s/{station.id}/access"
            class="num flex items-center gap-1.5 text-sm text-soft hover:text-ink"
          >
            <Headphones size={15} aria-hidden="true" />{t('listeners.n', { n: station.listeners })}
          </a>
        </div>
        <nav class="tabs" aria-label={station.name}>
          {#each Object.entries(pages) as [path, [, label, role]] (path)}
            {#if live.can(role)}
              <a
                href="/s/{station.id}{path ? '/' + path : ''}"
                aria-current={where.page === path ? 'page' : undefined}
                {@attach (node) => {
                  if (where.page === path)
                    node.scrollIntoView({ block: 'nearest', inline: 'center' })
                }}
              >
                {t(label)}
              </a>
            {/if}
          {/each}
        </nav>
      </div>
    {/if}
    {#if route.path === '/'}
      <Alerts />
      <Overview oncreate={() => (creating = true)} />
    {:else if route.path === '/library'}
      <LibraryPage />
    {:else if route.path === '/splits' && live.can('manager')}
      <Splits />
    {:else if splitting && live.can('manager')}
      {#key splitting[0]}<Split id={Number(splitting[0])} />{/key}
    {:else if route.path.startsWith('/downloads') && live.status?.downloads}
      <Downloads />
    {:else if route.path.startsWith('/admin') && live.can('admin')}
      <Admin />
    {:else if where && station && where.playlist}
      {#key route.path}<Playlist id={where.id} playlist={where.playlist} />{/key}
    {:else if where && station && Page}
      {#key route.path}<Page id={where.id} />{/key}
    {:else if live.connected}
      <h1>{t('not_found')}</h1>
      <a class="text-accent underline" href="/">{t('nav.overview')}</a>
    {/if}
  </main>
</div>

{#if listening || monitor.track}
  {const now = $derived(listening?.now)}
  <div
    class="fixed inset-x-3 bottom-3 z-10 mx-auto flex max-w-md items-center gap-3 rounded-2xl bg-panel p-2 pr-3 shadow-float lg:left-[16.5rem]"
  >
    {#if listening}
      <Cover src={now?.artwork} seed={now?.artist || now?.title || listening.name} />
    {:else}
      <Cover src={null} seed={monitor.track?.label} />
    {/if}
    <span class="min-w-0 grow text-sm">
      {#if listening}
        <span class="block" role="status">
          <span class="block truncate font-medium">{now?.title ?? listening.name}</span>
          <span class="block truncate text-soft">{listening.name}</span>
        </span>
      {:else}
        <span class="block truncate font-medium" role="status">{monitor.track?.label}</span>
        <span class="num flex items-center gap-2 text-xs text-soft">
          {clock(monitor.position)}
          <Range
            class="min-w-0 grow"
            max={monitor.duration || 1}
            step="any"
            bind:value={() => monitor.position, (to) => monitor.seek(to)}
            onkeydown={(e) => {
              const by = { ArrowLeft: -5, ArrowDown: -5, ArrowRight: 5, ArrowUp: 5 }[e.key]
              if (!by) return
              e.preventDefault()
              monitor.seek(Math.min(monitor.duration, Math.max(0, monitor.position + by)))
            }}
            disabled={!monitor.duration}
            aria-label={t('listen.position')}
            aria-valuetext="{clock(monitor.position)} / {clock(monitor.duration)}"
          />
          {clock(monitor.duration || null)}
        </span>
      {/if}
    </span>
    <Bars still={monitor.waiting} class="text-accent" />
    <button class="play-btn size-9" onclick={() => monitor.stop()} aria-label={t('listen.stop')}>
      <Square size={14} fill="currentColor" />
    </button>
  </div>
{/if}

{#if creating}<NewStation onclose={() => (creating = false)} />{/if}

<script lang="ts">
  import {
    CalendarDays,
    Hand,
    Headphones,
    History,
    LayoutList,
    Library,
    ListMusic,
    LogOut,
    Menu,
    Moon,
    Plus,
    RadioTower,
    Settings,
    ShieldCheck,
    SlidersVertical,
    Square,
    Sun,
    SunMoon,
    TriangleAlert,
    Wrench,
  } from '@lucide/svelte'
  import type { Component } from 'svelte'
  import { api, ok } from '../lib/api'
  import { monitor } from '../lib/audio.svelte'
  import { song } from '../lib/format'
  import { lang, t, type Key } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { route } from '../lib/route.svelte'
  import { theme } from '../lib/theme.svelte'
  import { attempt } from '../lib/toast.svelte'
  import StateDot from '../ui/StateDot.svelte'
  import Access from './Access.svelte'
  import Admin from './Admin.svelte'
  import Alerts from './Alerts.svelte'
  import HistoryPage from './History.svelte'
  import LibraryPage from './Library.svelte'
  import NewStation from './NewStation.svelte'
  import Overview from './Overview.svelte'
  import Playlist from './Playlist.svelte'
  import Playlists from './Playlists.svelte'
  import Requests from './Requests.svelte'
  import Schedule from './Schedule.svelte'
  import Sound from './Sound.svelte'
  import Station from './Station.svelte'
  import StationSettings from './StationSettings.svelte'

  let menu = $state(false)
  let creating = $state(false)

  const pages: Record<
    string,
    [Component<{ id: number }>, Key, typeof Menu, 'viewer' | 'operator' | 'manager' | 'admin']
  > = {
    '': [Station, 'nav.live', RadioTower, 'viewer'],
    playlists: [Playlists, 'nav.playlists', ListMusic, 'viewer'],
    schedule: [Schedule, 'nav.schedule', CalendarDays, 'viewer'],
    sound: [Sound, 'nav.sound', SlidersVertical, 'viewer'],
    requests: [Requests, 'nav.requests', Hand, 'operator'],
    history: [HistoryPage, 'nav.history', History, 'viewer'],
    access: [Access, 'nav.access', ShieldCheck, 'operator'],
    settings: [StationSettings, 'nav.settings', Settings, 'manager'],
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

  const themes = { auto: SunMoon, light: Sun, dark: Moon }
  const ThemeIcon = $derived(themes[theme.choice])
  const listening = $derived(monitor.station ? live.stations.get(monitor.station) : undefined)
</script>

{#snippet link(href: string, label: string, Icon: typeof Menu, inner = false)}
  {const here = $derived(route.path === href)}
  <a
    {href}
    aria-current={here ? 'page' : undefined}
    class="flex min-h-10 items-center gap-3 rounded-md px-3 {inner ? 'ml-4' : ''} {here
      ? 'bg-accent-soft font-medium text-ink'
      : 'text-soft hover:text-ink'}"
  >
    <Icon size={18} aria-hidden="true" />
    <span class="grow">{label}</span>
  </a>
{/snippet}

<div class="lg:grid lg:min-h-dvh lg:grid-cols-[16rem_minmax(0,1fr)]">
  <header
    class="sticky top-0 z-20 flex items-center gap-2 border-b border-line bg-panel px-2 py-1 lg:hidden"
  >
    <button
      class="icon-btn"
      aria-label={t('menu')}
      aria-expanded={menu}
      onclick={() => (menu = !menu)}
    >
      <Menu />
    </button>
    <span class="truncate font-head text-lg font-semibold">
      {station?.name ?? live.status?.name}
    </span>
    {#if station}<StateDot {station} />{/if}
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
    class="z-30 flex w-64 flex-col gap-1 overflow-y-auto border-r border-line bg-panel p-3 max-lg:fixed max-lg:inset-y-0 max-lg:left-0 lg:sticky lg:top-0 lg:h-dvh {menu
      ? ''
      : 'max-lg:hidden'}"
  >
    <a href="/" class="mb-3 flex items-center gap-3 px-2 pt-1">
      <img src="/icon.svg" alt="" class="size-9" />
      <span class="font-head text-xl font-semibold">{live.status?.name}</span>
    </a>
    {@render link('/', t('nav.overview'), LayoutList)}
    {#each live.list as s (s.id)}
      <a
        href="/s/{s.id}"
        class="flex min-h-10 items-center gap-3 rounded-md px-3 text-ink {where?.id === s.id
          ? 'font-semibold'
          : ''}"
      >
        <span class="grid w-[18px] place-items-center"><StateDot station={s} /></span>
        <span class="grow truncate">{s.name}</span>
        {#if s.listeners}
          <span class="num flex items-center gap-1 text-sm text-soft">
            <Headphones size={14} aria-hidden="true" />{s.listeners}<span class="sr-only">
              {t('listeners')}
            </span>
          </span>
        {/if}
      </a>
      {#if where?.id === s.id}
        {#each Object.entries(pages) as [path, [, label, Icon, role]] (path)}
          {#if live.can(role)}
            {@render link(`/s/${s.id}${path ? '/' + path : ''}`, t(label), Icon, true)}
          {/if}
        {/each}
      {/if}
    {/each}
    {#if live.can('admin')}
      <button
        class="flex min-h-10 items-center gap-3 rounded-md px-3 text-soft hover:text-ink"
        onclick={() => (creating = true)}
      >
        <Plus size={18} />{t('station.new')}
      </button>
    {/if}
    <hr class="my-2 border-line" />
    {@render link('/library', t('nav.library'), Library)}
    {#if live.can('admin')}{@render link('/admin', t('nav.admin'), Wrench)}{/if}
    <div class="mt-auto flex items-center gap-1 pt-4">
      <span class="grow truncate px-2 text-sm text-soft">{live.account?.name}</span>
      <button
        class="icon-btn w-auto! px-2 text-sm font-medium"
        onclick={() => lang.set(lang.code === 'es' ? 'en' : 'es')}
        aria-label={lang.code === 'es' ? 'English' : 'Español'}
      >
        {lang.code === 'es' ? 'EN' : 'ES'}
      </button>
      <button
        class="icon-btn"
        onclick={() =>
          theme.set(({ auto: 'light', light: 'dark', dark: 'auto' } as const)[theme.choice])}
        aria-label={t('theme')}
        title="{t('theme')}: {t(`theme.${theme.choice}`)}"
      >
        <ThemeIcon size={18} />
      </button>
      <button class="icon-btn" onclick={logout} aria-label={t('logout')} title={t('logout')}>
        <LogOut size={18} />
      </button>
    </div>
  </nav>

  <main class="mx-auto grid w-full max-w-7xl content-start gap-5 p-4 pb-24 sm:p-6 lg:px-8">
    {#if !live.connected}
      <p class="flex items-center gap-2 rounded-md bg-warn-soft px-4 py-2" role="status">
        <TriangleAlert size={18} />{t('reconnecting')}
      </p>
    {/if}
    {#if route.path === '/'}
      <Alerts />
      <Overview oncreate={() => (creating = true)} />
    {:else if route.path === '/library'}
      <LibraryPage />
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
  <div
    class="fixed right-4 bottom-4 z-10 flex max-w-[calc(100vw-2rem)] items-center gap-3 rounded-lg border border-line bg-raised py-1.5 pr-1.5 pl-4 shadow-lg"
    role="status"
  >
    <Headphones size={18} class="shrink-0 text-accent" aria-hidden="true" />
    <span class="min-w-0 truncate">
      {#if listening}<strong>{listening.name}</strong>
        {listening.now ? song(listening.now) : ''}{:else}{monitor.track?.label}{/if}
    </span>
    <button class="icon-btn" onclick={() => monitor.stop()} aria-label={t('listen.stop')}>
      <Square size={18} />
    </button>
  </div>
{/if}

{#if creating}<NewStation onclose={() => (creating = false)} />{/if}

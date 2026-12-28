<script lang="ts">
  import { CalendarClock, Link2, Megaphone, MousePointerClick, Plus, Shuffle } from '@lucide/svelte'
  import { api, ok, type S } from '../lib/api'
  import { colorsOf } from '../lib/colors'
  import { span } from '../lib/format'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { route } from '../lib/route.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Empty from '../ui/Empty.svelte'
  import { hours, kindText } from '../ui/kind'
  import PlaylistDialog from './PlaylistDialog.svelte'

  let { id }: { id: number } = $props()
  let list = $state.raw<S['Playlist'][] | null>(null)
  let wheels = $state.raw<S['Clockwheel'][]>([])
  /** The same as in the schedule, where clockwheels have colors as well. */
  const colors = $derived(colorsOf(list ?? [], wheels)[0]!)
  const ICONS = {
    rotation: Shuffle,
    scheduled: CalendarClock,
    every_songs: Megaphone,
    every_minutes: Megaphone,
    hourly: Megaphone,
    manual: MousePointerClick,
  }
  let creating = $state(false)

  $effect(() => {
    void live.libraryVersion
    void live.playlists.get(id)
    const params = { path: { station: id } }
    attempt(async () => {
      ;[list, wheels] = await Promise.all([
        ok(api.GET('/api/v1/stations/{station}/playlists', { params })),
        ok(api.GET('/api/v1/stations/{station}/clockwheels', { params })),
      ])
    })
  })
</script>

<header class="flex flex-wrap items-center justify-between gap-3">
  <h1>{t('nav.playlists')}</h1>
  {#if live.can('manager')}
    <button class="btn btn-primary" onclick={() => (creating = true)}>
      <Plus size={18} />{t('playlist.new')}
    </button>
  {/if}
</header>
<p class="hint max-w-prose">{t('playlists.help')}</p>
{#if list && !list.length}
  <div class="panel"><Empty text={t('playlists.empty')} /></div>
{/if}
<ul class="grid gap-4 sm:grid-cols-[repeat(auto-fill,minmax(17rem,1fr))]">
  {#each list ?? [] as p (p.id)}
    {const color = $derived(colors.get(p.id)!)}
    {const Icon = $derived(ICONS[p.settings.kind.type])}
    <li class={p.enabled ? '' : 'opacity-60'}>
      <a
        href="/s/{id}/playlists/{p.id}"
        class="panel group flex h-full flex-col gap-4 p-4 hover:border-soft"
      >
        <span class="flex items-start justify-between gap-3">
          <span
            class="grid size-12 place-items-center rounded-xl text-white"
            style:background="linear-gradient(135deg, {color}, color-mix(in oklab, {color} 62%, #000))"
          >
            <Icon size={22} aria-hidden="true" />
          </span>
          <span class="flex flex-wrap justify-end gap-1">
            {#if !p.enabled}<span class="tag">{t('disabled')}</span>{/if}
            {#if p.source || p.shared_with.length}
              <span class="tag gap-1"><Link2 size={12} />{t('share.tag')}</span>
            {/if}
            {#if p.rules.length}<span class="tag">{t('rules.tag')}</span>{/if}
            {#if p.settings.jingle}<span class="tag">{t('jingle')}</span>{/if}
          </span>
        </span>
        <span class="min-w-0">
          <span class="block truncate text-base font-semibold tracking-tight">{p.name}</span>
          <span class="hint block">{kindText(p.settings.kind)}</span>
          {#if p.settings.windows?.length}
            <span class="hint num block truncate">{hours(p.settings.windows)}</span>
          {/if}
          {#if p.settings.moods?.length}
            <span class="hint block truncate">{t('moods')}: {p.settings.moods.join(', ')}</span>
          {/if}
        </span>
        <span class="num mt-auto border-t border-line pt-3 text-sm text-soft">
          {t('tracks.n', { n: p.tracks })} · {span(p.seconds)}
        </span>
      </a>
    </li>
  {/each}
</ul>
{#if creating}
  <PlaylistDialog
    station={id}
    onclose={() => (creating = false)}
    onsaved={(p) => p && route.go(`/s/${id}/playlists/${p.id}`)}
  />
{/if}

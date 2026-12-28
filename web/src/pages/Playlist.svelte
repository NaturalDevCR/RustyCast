<script lang="ts">
  import {
    ArrowDown,
    ArrowLeft,
    ArrowUp,
    Folder,
    FolderPlus,
    Link2,
    ListPlus,
    Settings,
    Share2,
    X,
  } from '@lucide/svelte'
  import { api, ok, type S } from '../lib/api'
  import { clock, span } from '../lib/format'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { route } from '../lib/route.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Cover from '../ui/Cover.svelte'
  import Empty from '../ui/Empty.svelte'
  import { kindText } from '../ui/kind'
  import TrackPicker from '../ui/TrackPicker.svelte'
  import PlaylistDialog from './PlaylistDialog.svelte'
  import PlaylistRules from './PlaylistRules.svelte'
  import ShareList from './ShareList.svelte'

  let { id, playlist }: { id: number; playlist: number } = $props()
  const params = $derived({ path: { station: id, playlist } })
  const manager = $derived(live.can('manager'))
  const PATH = '/api/v1/stations/{station}/playlists/{playlist}'

  let p = $state.raw<S['Playlist'] | null>(null)
  /** The tracks of a shared list are changed at its origin. */
  const own = $derived(manager && !p?.source)
  let tracks = $state.raw<S['Track'][]>([])
  let total = $state(0)
  let entries = $state.raw<S['PlaylistEntry'][]>([])
  let folders = $state.raw<S['Folder'][]>([])
  let editing = $state(false)
  let picking = $state(false)
  let sharing = $state(false)
  let shown = $state(100)
  const weights = $derived(new Map(entries.map((e) => [e.track, e.weight])))
  const movable = $derived(own && p?.settings.order === 'sequential')

  async function load() {
    await attempt(async () => {
      const station = { params: { path: { station: id } } }
      const query = { playlist, limit: Math.min(shown, 500) }
      const [list, page, own, dirs] = await Promise.all([
        ok(api.GET('/api/v1/stations/{station}/playlists', station)),
        ok(api.GET('/api/v1/tracks', { params: { query } })),
        ok(api.GET(`${PATH}/tracks`, { params })),
        ok(api.GET('/api/v1/folders', { params: { query: { station: id } } })),
      ])
      p = list.find((x) => x.id === playlist) ?? null
      if (!p) return route.go(`/s/${id}/playlists`, true)
      tracks = page.tracks
      total = page.total
      entries = own
      folders = dirs
    })
  }
  $effect(() => {
    void live.libraryVersion
    void shown
    load()
  })

  const change = (work: () => Promise<unknown>, done?: string) =>
    attempt(async () => {
      await work()
      await load()
    }, done)

  const add = (track: S['Track']) =>
    change(
      () => ok(api.POST(`${PATH}/tracks`, { params, body: { tracks: [track.id] } })),
      t('playlist.added', { title: track.title }),
    )
  const remove = (track: number) =>
    change(() => ok(api.POST(`${PATH}/tracks/remove`, { params, body: { tracks: [track] } })))
  const setFolders = (list: string[]) =>
    change(() => ok(api.PUT(`${PATH}/folders`, { params, body: { folders: list } })))
  const setWeight = (track: number, weight: number) =>
    change(() =>
      ok(
        api.PUT(`${PATH}/tracks/{track}`, {
          params: { path: { ...params.path, track } },
          body: { weight },
        }),
      ),
    )
  function move(track: number, by: number) {
    const order = entries.map((e) => e.track)
    const i = order.indexOf(track)
    order.splice(i, 1)
    order.splice(i + by, 0, track)
    return change(() => ok(api.PUT(`${PATH}/order`, { params, body: { tracks: order } })))
  }
</script>

{#if p}
  <header class="flex flex-wrap items-center gap-3">
    <a class="icon-btn" href="/s/{id}/playlists" aria-label={t('nav.playlists')}><ArrowLeft /></a>
    <div class="min-w-0 grow">
      <h1 class="truncate">{p.name}</h1>
      <p class="hint">
        {kindText(p.settings.kind)} · {t('tracks.n', { n: p.tracks })} · {span(p.seconds)}
        {#if !p.enabled}<span class="tag ml-1">{t('disabled')}</span>{/if}
      </p>
    </div>
    {#if manager}
      <button class="btn" onclick={() => (editing = true)}>
        <Settings size={18} />{t('nav.settings')}
      </button>
      {#if own}
        {#if live.stations.size > 1}
          <button class="btn" onclick={() => (sharing = true)}>
            <Share2 size={18} />{t('share')}
          </button>
        {/if}
        <button class="btn btn-primary" onclick={() => (picking = true)}>
          <ListPlus size={18} />{t('playlist.add_tracks')}
        </button>
      {/if}
    {/if}
  </header>

  {#if p.source}
    {const from = $derived(live.stations.get(p.source.station))}
    <section class="panel flex flex-wrap items-center gap-3 p-4">
      <Link2 size={20} class="shrink-0 text-soft" />
      <div class="min-w-0 grow basis-60">
        <h2>
          {t('share.from', { name: p.source.name, station: from?.name ?? t('share.from_other') })}
        </h2>
        <p class="hint">{t('share.from_hint')}</p>
      </div>
      {#if from}
        <a class="btn" href="/s/{p.source.station}/playlists/{p.source.playlist}">{t('open')}</a>
      {/if}
      {#if manager}
        <button
          class="btn"
          onclick={() =>
            change(() => ok(api.POST(`${PATH}/unlink`, { params })), t('share.unlinked'))}
        >
          {t('share.unlink')}
        </button>
      {/if}
    </section>
  {/if}

  <section class="panel grid gap-3 p-4">
    <h2>{t('playlist.folders')}</h2>
    <p class="hint">{t('playlist.folders_hint')}</p>
    <div class="flex flex-wrap items-center gap-2">
      {#each p.folders as folder (folder)}
        <span class="flex min-h-10 items-center gap-2 rounded-md border border-line bg-raised pl-3">
          <Folder size={16} aria-hidden="true" />{folder || t('library.root')}
          {#if own}
            <button
              class="icon-btn"
              aria-label="{t('remove')}: {folder || t('library.root')}"
              onclick={() => setFolders(p!.folders.filter((f) => f !== folder))}
            >
              <X size={16} />
            </button>
          {:else}<span class="w-1"></span>{/if}
        </span>
      {/each}
      {#if own}
        <label class="btn relative">
          <FolderPlus size={18} />{t('playlist.add_folder')}
          <select
            class="absolute inset-0 cursor-pointer opacity-0"
            aria-label={t('playlist.add_folder')}
            value="-"
            onchange={(e) => {
              setFolders([...p!.folders, e.currentTarget.value])
              e.currentTarget.value = '-'
            }}
          >
            <option value="-" disabled>{t('playlist.add_folder')}</option>
            {#each folders.filter((f) => !p!.folders.includes(f.path)) as f (f.path)}
              <option value={f.path}>{f.path || t('library.root')}</option>
            {/each}
          </select>
        </label>
      {/if}
    </div>
  </section>

  {#key p.id}
    <PlaylistRules playlist={p} {folders} {own} onsaved={load} />
  {/key}

  <ol class="panel">
    {#each tracks as track (track.id)}
      {const weight = $derived(weights.get(track.id))}
      {const at = $derived(entries.findIndex((e) => e.track === track.id))}
      <li class="flex items-center gap-3 border-b border-line px-4 py-1.5 last:border-0">
        <Cover
          src={track.has_artwork ? `/api/v1/tracks/${track.id}/artwork` : null}
          seed={track.artist || track.title}
          size="size-10"
        />
        <div class="min-w-0 grow">
          <div class="truncate font-medium">{track.title}</div>
          <div class="hint truncate">
            {track.artist || '–'}
            {#if track.missing}<span class="tag">{t('track.missing')}</span>{/if}
            {#if track.analysis === 'failed'}<span class="tag">{t('track.failed')}</span>{/if}
          </div>
        </div>
        <span class="num hint">{clock(track.duration)}</span>
        {#if own}
          {#if weight === undefined}
            <span class="tag" title={t('playlist.from_folder')}>
              <Folder size={14} /><span class="sr-only">{t('playlist.from_folder')}</span>
            </span>
          {:else}
            {#if p.settings.order === 'weighted'}
              <input
                class="input num w-16!"
                type="number"
                min="1"
                max="25"
                value={weight}
                aria-label="{t('playlist.weight')}: {track.title}"
                title={t('playlist.weight')}
                onchange={(e) => setWeight(track.id, e.currentTarget.valueAsNumber || 1)}
              />
            {/if}
            {#if movable}
              <button
                class="icon-btn"
                disabled={at === 0}
                aria-label="{t('up')}: {track.title}"
                onclick={() => move(track.id, -1)}
              >
                <ArrowUp size={18} />
              </button>
              <button
                class="icon-btn"
                disabled={at === entries.length - 1}
                aria-label="{t('down')}: {track.title}"
                onclick={() => move(track.id, 1)}
              >
                <ArrowDown size={18} />
              </button>
            {/if}
            <button
              class="icon-btn"
              title={t('remove')}
              aria-label="{t('remove')}: {track.title}"
              onclick={() => remove(track.id)}
            >
              <X size={18} />
            </button>
          {/if}
        {/if}
      </li>
    {:else}
      <li><Empty text={t('playlist.empty')} /></li>
    {/each}
  </ol>
  {#if total > tracks.length && shown < 500}
    <button class="btn justify-self-center" onclick={() => (shown += 200)}>{t('more')}</button>
  {/if}
{/if}

{#if editing && p}
  <PlaylistDialog
    station={id}
    playlist={p}
    onclose={() => (editing = false)}
    onsaved={(x) => (x ? load() : route.go(`/s/${id}/playlists`, true))}
  />
{/if}
{#if picking}
  <TrackPicker
    title={t('playlist.add_tracks')}
    station={id}
    onclose={() => (picking = false)}
    onpick={add}
  />
{/if}
{#if sharing && p}
  <ShareList playlist={p} onclose={() => (sharing = false)} onsaved={load} />
{/if}

<script lang="ts">
  import {
    ArrowDown,
    ArrowLeft,
    ArrowUp,
    Ellipsis,
    Folder,
    FolderInput,
    FolderPlus,
    Headphones,
    Link2,
    ListEnd,
    ListPlus,
    Music,
    Settings,
    Share2,
    Square,
    Trash2,
    Undo2,
    X,
  } from '@lucide/svelte'
  import { SvelteSet } from 'svelte/reactivity'
  import { api, ok, type S } from '../lib/api'
  import { clock, song, span } from '../lib/format'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { monitor } from '../lib/audio.svelte'
  import { route } from '../lib/route.svelte'
  import { attempt } from '../lib/toast.svelte'
  import { parent } from '../lib/tree'
  import { ask } from '../ui/ask.svelte'
  import Cover from '../ui/Cover.svelte'
  import Empty from '../ui/Empty.svelte'
  import { kindText } from '../ui/kind'
  import Menu, { type Entry } from '../ui/Menu.svelte'
  import TrackPicker from '../ui/TrackPicker.svelte'
  import AddToPlaylist from './AddToPlaylist.svelte'
  import MoveTracks from './MoveTracks.svelte'
  import PlaylistDialog from './PlaylistDialog.svelte'
  import PlaylistRules from './PlaylistRules.svelte'
  import ShareList from './ShareList.svelte'
  import TrackDialog from './TrackDialog.svelte'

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
  /** Songs that somebody took out, although the folders or rules bring them. */
  let excluded = $state.raw<S['Track'][]>([])
  const chosen = new SvelteSet<number>()
  let open = $state.raw<S['Track'] | null>(null)
  let menu = $state.raw<{ x: number; y: number; entries: Entry[] } | null>(null)
  /** Where some songs shall go: into another playlist too, or instead, or to another folder. */
  let asked = $state.raw<{ what: 'also' | 'other' | 'folder'; tracks: number[] } | null>(null)
  const weights = $derived(new Map(entries.map((e) => [e.track, e.weight])))
  const movable = $derived(own && p?.settings.order === 'sequential')

  async function load() {
    await attempt(async () => {
      const station = { params: { path: { station: id } } }
      const query = { playlist, limit: Math.min(shown, 500) }
      const [list, page, own, dirs, out] = await Promise.all([
        ok(api.GET('/api/v1/stations/{station}/playlists', station)),
        ok(api.GET('/api/v1/tracks', { params: { query } })),
        ok(api.GET(`${PATH}/tracks`, { params })),
        ok(api.GET('/api/v1/folders', { params: { query: { station: id } } })),
        ok(api.GET(`${PATH}/tracks/excluded`, { params })),
      ])
      p = list.find((x) => x.id === playlist) ?? null
      if (!p) return route.go(`/s/${id}/playlists`, true)
      tracks = page.tracks
      total = page.total
      entries = own
      folders = dirs
      excluded = out
      const here = new Set(tracks.map((x) => x.id))
      for (const track of chosen) if (!here.has(track)) chosen.delete(track)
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
  const remove = (tracks: number[]) =>
    change(
      () => ok(api.POST(`${PATH}/tracks/remove`, { params, body: { tracks } })),
      t('playlist.taken_out', { n: tracks.length }),
    )
  const readmit = (tracks: number[]) =>
    change(() => ok(api.POST(`${PATH}/tracks/readmit`, { params, body: { tracks } })))
  async function trash(tracks: number[]) {
    const n = tracks.length
    if (await ask(t('library.trash_ask', { n }), t('library.trash')))
      await change(() => ok(api.POST('/api/v1/tracks/trash', { body: { tracks } })))
  }
  const settle = () => {
    chosen.clear()
    return load()
  }
  /** The folder that songs have in common. */
  function folderOf(ids: number[]): string | null {
    const all = new Set(tracks.filter((x) => ids.includes(x.id)).map((x) => parent(x.path)))
    return all.size === 1 ? [...all][0]! : null
  }
  const actions = (tracks: number[]): Entry[] => [
    { label: t('playlist.take_out'), icon: X, run: () => remove(tracks) },
    {
      label: t('playlist.to_other'),
      icon: ListEnd,
      run: () => (asked = { what: 'other', tracks }),
    },
    {
      label: t('library.to_playlist'),
      icon: ListPlus,
      run: () => (asked = { what: 'also', tracks }),
    },
    {
      label: t('playlist.to_folder'),
      icon: FolderInput,
      run: () => (asked = { what: 'folder', tracks }),
    },
    { label: t('library.trash'), icon: Trash2, bad: true, run: () => trash(tracks) },
  ]
  /** For the song itself, or for all chosen ones if it is one of them. */
  function context(e: MouseEvent, track: S['Track']) {
    e.preventDefault()
    const box = (e.currentTarget as HTMLElement).getBoundingClientRect()
    // The keyboard has no position.
    const [x, y] = e.clientX || e.clientY ? [e.clientX, e.clientY] : [box.left, box.bottom]
    const many = chosen.has(track.id) && chosen.size > 1
    const first = { label: t('open'), icon: Music, run: () => (open = track) }
    const rest = actions(many ? [...chosen] : [track.id])
    const at = movable && !many ? entries.findIndex((x) => x.track === track.id) : -1
    if (at > 0) rest.unshift({ label: t('up'), icon: ArrowUp, run: () => move(track.id, -1) })
    if (at >= 0 && at < entries.length - 1)
      rest.unshift({ label: t('down'), icon: ArrowDown, run: () => move(track.id, 1) })
    menu = { x, y, entries: many ? rest : [first, ...rest] }
  }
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

  <div class="panel">
    {#if own && tracks.length}
      <div class="flex items-center gap-3 border-b border-line px-4 py-2.5">
        <label class="flex items-center gap-3 text-sm text-soft">
          <input
            type="checkbox"
            checked={chosen.size === tracks.length}
            indeterminate={chosen.size > 0 && chosen.size < tracks.length}
            onchange={() =>
              chosen.size ? chosen.clear() : tracks.forEach((x) => chosen.add(x.id))}
          />
          {t('library.select_all')}
        </label>
      </div>
    {/if}
    <ol aria-label={t('playlist.songs')}>
      {#each tracks as track (track.id)}
        {const weight = $derived(weights.get(track.id))}
        {const at = $derived(entries.findIndex((e) => e.track === track.id))}
        {const playing = $derived(monitor.track?.id === track.id)}
        <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
        <li
          class="flex items-center gap-3 border-b border-line px-4 py-1.5 last:border-0 {chosen.has(
            track.id,
          )
            ? 'bg-ink/6'
            : ''}"
          oncontextmenu={(e) => own && context(e, track)}
        >
          {#if own}
            <input
              type="checkbox"
              class="shrink-0"
              aria-label={track.title}
              checked={chosen.has(track.id)}
              onchange={() => chosen.delete(track.id) || chosen.add(track.id)}
            />
          {/if}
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
          {#if own && weight === undefined}
            <span class="tag max-sm:hidden" title={t('playlist.from_folder')}>
              <Folder size={14} /><span class="sr-only">{t('playlist.from_folder')}</span>
            </span>
          {/if}
          <span class="num hint">{clock(track.duration)}</span>
          {#if own && weight !== undefined}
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
                class="icon-btn max-sm:hidden"
                disabled={at === 0}
                aria-label="{t('up')}: {track.title}"
                onclick={() => move(track.id, -1)}
              >
                <ArrowUp size={18} />
              </button>
              <button
                class="icon-btn max-sm:hidden"
                disabled={at === entries.length - 1}
                aria-label="{t('down')}: {track.title}"
                onclick={() => move(track.id, 1)}
              >
                <ArrowDown size={18} />
              </button>
            {/if}
          {/if}
          <div class="flex shrink-0">
            <button
              class="icon-btn"
              disabled={track.missing}
              title={t(playing ? 'listen.stop' : 'listen.here')}
              aria-label="{t(playing ? 'listen.stop' : 'listen.here')}: {track.title}"
              onclick={() => monitor.toggleTrack(track.id, song(track))}
            >
              {#if playing}<Square size={18} />{:else}<Headphones size={18} />{/if}
            </button>
            {#if own}
              <button
                class="icon-btn max-sm:hidden"
                title={t('playlist.take_out')}
                aria-label="{t('remove')}: {track.title}"
                onclick={() => remove([track.id])}
              >
                <X size={18} />
              </button>
              <button
                class="icon-btn"
                title={t('actions')}
                aria-label="{t('actions')}: {track.title}"
                onclick={(e) => context(e, track)}
              >
                <Ellipsis size={18} />
              </button>
            {/if}
          </div>
        </li>
      {:else}
        <li><Empty text={t('playlist.empty')} /></li>
      {/each}
    </ol>
  </div>
  {#if chosen.size}
    <div
      class="sticky z-10 flex flex-wrap items-center gap-1 rounded-xl border border-line bg-panel p-1.5 text-sm shadow-float {monitor.open
        ? 'bottom-21'
        : 'bottom-3'}"
      role="toolbar"
      aria-label={t('library.selection')}
    >
      <strong class="px-2">{t('library.selected', { n: chosen.size })}</strong>
      {#each actions([...chosen]) as a (a.label)}
        <button
          class="btn btn-quiet px-2.5! {a.bad ? 'btn-bad' : ''}"
          title={a.label}
          onclick={a.run}
        >
          <a.icon size={16} /><span class="max-sm:sr-only">{a.label}</span>
        </button>
      {/each}
      <button class="btn btn-quiet ml-auto" onclick={() => chosen.clear()}>{t('cancel')}</button>
    </div>
  {/if}
  {#if total > tracks.length && shown < 500}
    <button class="btn justify-self-center" onclick={() => (shown += 200)}>{t('more')}</button>
  {/if}
  {#if excluded.length}
    <details class="panel p-4">
      <summary class="cursor-pointer font-medium">
        {t('playlist.excluded', { n: excluded.length })}
      </summary>
      <p class="hint mt-2">{t('playlist.excluded_hint')}</p>
      <ul class="mt-2">
        {#each excluded as track (track.id)}
          <li class="flex items-center gap-3 border-t border-line py-1.5">
            <span class="min-w-0 grow">
              <span class="block truncate font-medium">{track.title}</span>
              <span class="hint block truncate">{track.artist || '–'}</span>
            </span>
            {#if own}
              <button
                class="btn"
                aria-label="{t('playlist.readmit')}: {track.title}"
                onclick={() => readmit([track.id])}
              >
                <Undo2 size={16} /><span class="max-sm:hidden">{t('playlist.readmit')}</span>
              </button>
            {/if}
          </li>
        {/each}
      </ul>
    </details>
  {/if}
{/if}

{#if menu}
  {#key menu}<Menu {...menu} onclose={() => (menu = null)} />{/key}
{/if}
{#if asked?.what === 'folder'}
  <MoveTracks
    tracks={asked.tracks}
    from={folderOf(asked.tracks)}
    hint={t('playlist.to_folder_hint')}
    onclose={() => (asked = null)}
    ondone={settle}
  />
{:else if asked}
  <AddToPlaylist
    title={t(asked.what === 'other' ? 'playlist.to_other' : 'library.to_playlist')}
    tracks={asked.tracks}
    except={playlist}
    onclose={() => (asked = null)}
    ondone={() => (asked?.what === 'other' ? remove(asked.tracks) : settle())}
  />
{/if}
{#if open}
  <TrackDialog track={open} onclose={() => (open = null)} onsaved={load} />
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

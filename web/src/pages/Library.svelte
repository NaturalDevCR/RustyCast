<script lang="ts">
  import {
    Copy as CopyIcon,
    Folder,
    FolderPlus,
    FolderUp,
    Headphones,
    ListPlus,
    Music,
    Pencil,
    RefreshCw,
    Square,
    Trash2,
    Upload,
  } from '@lucide/svelte'
  import { SvelteSet } from 'svelte/reactivity'
  import { api, ok, type S } from '../lib/api'
  import { monitor } from '../lib/audio.svelte'
  import { bytes, clock, dateTime, song, span } from '../lib/format'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { attempt } from '../lib/toast.svelte'
  import { dropped, uploads } from '../lib/upload.svelte'
  import { ask } from '../ui/ask.svelte'
  import Cover from '../ui/Cover.svelte'
  import Dialog from '../ui/Dialog.svelte'
  import Empty from '../ui/Empty.svelte'
  import Field from '../ui/Field.svelte'
  import AddToPlaylist from './AddToPlaylist.svelte'
  import BulkTags from './BulkTags.svelte'
  import Duplicates from './Duplicates.svelte'
  import TrackDialog from './TrackDialog.svelte'
  import UploadList from './UploadList.svelte'

  const manager = $derived(live.can('manager'))
  const PAGE = 100

  let folder = $state<string | null>(null)
  let search = $state('')
  let filter = $state<S['TrackFilter']>('all')
  let sort = $state<S['TrackSort']>('added')
  let descending = $state(true)
  let shown = $state(PAGE)
  let tracks = $state.raw<S['Track'][] | null>(null)
  let total = $state(0)
  let folders = $state.raw<S['Folder'][]>([])
  let missingAll = $state<number>(0)
  const chosen = new SvelteSet<number>()
  let dialog = $state<'folder' | 'rename' | 'move' | 'tags' | 'playlist' | 'duplicates' | null>(
    null,
  )
  let open = $state.raw<S['Track'] | null>(null)
  let text = $state('')
  let hovering = $state(false)
  let run = 0

  async function load() {
    const mine = ++run
    const query = {
      search,
      folder: folder ?? undefined,
      filter,
      sort,
      descending,
      limit: Math.min(shown, 500),
    }
    const page = await ok(api.GET('/api/v1/tracks', { params: { query } })).catch(() => null)
    if (mine !== run || !page) return
    tracks = page.tracks
    total = page.total
    const here = new Set(page.tracks.map((x) => x.id))
    for (const id of chosen) if (!here.has(id)) chosen.delete(id)
  }
  $effect(() => {
    void [folder, filter, sort, descending, shown, live.libraryVersion]
    void search
    const timer = setTimeout(load, 120)
    return () => clearTimeout(timer)
  })
  $effect(() => {
    void live.libraryVersion
    ok(api.GET('/api/v1/folders')).then((x) => (folders = x), console.error)
  })

  const work = (f: () => Promise<unknown>, done?: string) =>
    attempt(async () => {
      await f()
      chosen.clear()
      dialog = null
      await load()
    }, done)
  const ids = () => ({ body: { tracks: [...chosen] } })

  async function trash() {
    if (await ask(t('library.trash_ask', { n: chosen.size }), t('library.trash')))
      await work(() => ok(api.POST('/api/v1/tracks/trash', ids())))
  }
  async function purge() {
    if (await ask(t('library.purge_ask', { n: chosen.size }), t('library.purge')))
      await work(() => ok(api.POST('/api/v1/tracks/purge', ids())))
  }
  async function deleteFolder() {
    const path = folder!
    if (!(await ask(t('folder.delete_ask', { name: path }), t('delete')))) return
    if (await work(() => ok(api.POST('/api/v1/folders/delete', { body: { path } })))) folder = null
  }
  async function submit(e: SubmitEvent) {
    e.preventDefault()
    const name = text.trim()
    if (dialog === 'folder') {
      const path = folder ? `${folder}/${name}` : name
      await work(() => ok(api.POST('/api/v1/folders', { body: { path } })))
      folders = await ok(api.GET('/api/v1/folders'))
    } else {
      const from = folder!
      const to = [...from.split('/').slice(0, -1), name].join('/')
      if (await work(() => ok(api.POST('/api/v1/folders/rename', { body: { from, to } }))))
        folder = to
    }
  }
  const move = (to: string) =>
    work(() => ok(api.POST('/api/v1/tracks/move', { body: { tracks: [...chosen], folder: to } })))

  function pick(input: HTMLInputElement) {
    const files = [...(input.files ?? [])].map((file) => ({
      file,
      path: file.webkitRelativePath || file.name,
    }))
    uploads.add(files, folder ?? '')
    input.value = ''
  }
  async function drop(e: DragEvent) {
    e.preventDefault()
    hovering = false
    if (manager && e.dataTransfer) uploads.add(await dropped(e.dataTransfer), folder ?? '')
  }
  function order(by: S['TrackSort']) {
    if (sort === by) descending = !descending
    else [sort, descending] = [by, by === 'added']
  }
  function show(to: string | null) {
    folder = to
    shown = PAGE
    chosen.clear()
  }
  const all = $derived(!!tracks?.length && tracks.every((x) => chosen.has(x.id)))
  $effect(() => {
    missingAll = live.library?.missing ?? 0
  })
  const filters: S['TrackFilter'][] = ['all', 'unassigned', 'problems', 'trash']
</script>

{#snippet head(by: S['TrackSort'], label: string, extra = '')}
  <th class={extra} aria-sort={sort === by ? (descending ? 'descending' : 'ascending') : undefined}>
    <button class="font-medium" onclick={() => order(by)}>
      {label}{sort === by ? (descending ? ' ↓' : ' ↑') : ''}
    </button>
  </th>
{/snippet}

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="grid gap-5"
  ondragover={(e) => {
    if (!manager || !e.dataTransfer?.types.includes('Files')) return
    e.preventDefault()
    hovering = true
  }}
  ondragleave={(e) => e.target === e.currentTarget && (hovering = false)}
  ondrop={drop}
>
  <header class="flex flex-wrap items-center gap-3">
    <div class="grow">
      <h1>{t('nav.library')}</h1>
      {#if live.library}
        <p class="hint">
          {t('tracks.n', { n: live.library.tracks })} · {span(live.library.seconds)} · {bytes(
            live.library.bytes,
          )}
          {#if live.library.pending}
            · {t('library.pending', { n: live.library.pending })}{/if}
          {#if missingAll}· {t('library.missing', { n: missingAll })}{/if}
        </p>
      {/if}
    </div>
    {#if manager}
      <button
        class="icon-btn"
        title={t('library.scan')}
        aria-label={t('library.scan')}
        onclick={() => attempt(() => ok(api.POST('/api/v1/library/scan')), t('library.scanning'))}
      >
        <RefreshCw size={18} />
      </button>
      <button class="btn" onclick={() => (dialog = 'duplicates')}>
        <CopyIcon size={18} />{t('duplicates')}
      </button>
      <label class="btn focus-within:outline-2 focus-within:outline-accent">
        <FolderUp size={18} />{t('upload.folder')}
        <input
          type="file"
          class="sr-only"
          webkitdirectory
          multiple
          onchange={(e) => pick(e.currentTarget)}
        />
      </label>
      <label class="btn btn-primary focus-within:outline-2 focus-within:outline-accent">
        <Upload size={18} />{t('upload')}
        <input
          type="file"
          class="sr-only"
          multiple
          accept="audio/*,.mp3,.m4a,.m4b,.flac,.ogg,.opus,.wav,.aif,.aiff,.caf,.wma,.ape,.wv,.mka"
          onchange={(e) => pick(e.currentTarget)}
        />
      </label>
    {/if}
  </header>

  {#if hovering}
    <p class="rounded-lg border-2 border-dashed border-accent p-6 text-center text-lg">
      {t('upload.drop', { folder: folder || t('library.root') })}
    </p>
  {/if}
  <UploadList />

  <div class="grid items-start gap-5 lg:grid-cols-[15rem_minmax(0,1fr)]">
    <aside class="grid gap-2">
      <select
        class="input lg:hidden"
        aria-label={t('folders')}
        value={folder ?? '-'}
        onchange={(e) => show(e.currentTarget.value === '-' ? null : e.currentTarget.value)}
      >
        <option value="-">{t('library.all')}</option>
        {#each folders as f (f.path)}<option value={f.path}>
            {f.path || t('library.root')}
          </option>{/each}
      </select>
      <nav class="max-lg:hidden" aria-label={t('folders')}>
        <button
          class="flex min-h-9 w-full items-center gap-2 rounded-md px-2 text-left {folder === null
            ? 'bg-ink/8 font-medium'
            : 'hover:bg-panel'}"
          onclick={() => show(null)}
        >
          <Music size={16} />{t('library.all')}
        </button>
        {#each folders as f (f.path)}
          <button
            class="flex min-h-9 w-full items-center gap-2 rounded-md px-2 text-left {folder ===
            f.path
              ? 'bg-ink/8 font-medium'
              : 'hover:bg-panel'}"
            style:padding-left="{0.5 + (f.path ? f.path.split('/').length - 1 : 0)}rem"
            onclick={() => show(f.path)}
          >
            <Folder size={16} class="shrink-0" />
            <span class="grow truncate">{f.path.split('/').at(-1) || t('library.root')}</span>
            <span class="num hint">{f.tracks || ''}</span>
          </button>
        {/each}
      </nav>
      {#if manager}
        <div class="flex flex-wrap gap-1">
          <button class="btn btn-quiet px-2!" onclick={() => ((text = ''), (dialog = 'folder'))}>
            <FolderPlus size={18} />{t('folder.new')}
          </button>
          {#if folder}
            <button
              class="icon-btn"
              aria-label={t('folder.rename')}
              title={t('folder.rename')}
              onclick={() => ((text = folder!.split('/').at(-1)!), (dialog = 'rename'))}
            >
              <Pencil size={18} />
            </button>
            <button
              class="icon-btn"
              aria-label={t('folder.delete')}
              title={t('folder.delete')}
              onclick={deleteFolder}
            >
              <Trash2 size={18} />
            </button>
          {/if}
        </div>
      {/if}
    </aside>

    <div class="grid min-w-0 gap-3">
      <div class="flex flex-wrap gap-2">
        <input
          type="search"
          class="input grow basis-60"
          placeholder={t('library.search')}
          aria-label={t('library.search')}
          bind:value={search}
        />
        <select
          class="input w-auto!"
          aria-label={t('filter')}
          bind:value={() => filter, (v) => ((filter = v), chosen.clear())}
        >
          {#each filters as f (f)}<option value={f}>{t(`filter.${f}`)}</option>{/each}
        </select>
      </div>

      {#if chosen.size}
        <div
          class="sticky top-14 z-10 flex flex-wrap items-center gap-2 rounded-lg border border-accent bg-raised px-3 py-2 lg:top-3"
          role="toolbar"
          aria-label={t('library.selection')}
        >
          <strong class="mr-2">{t('library.selected', { n: chosen.size })}</strong>
          {#if filter === 'trash'}
            <button
              class="btn"
              onclick={() => work(() => ok(api.POST('/api/v1/tracks/restore', ids())))}
            >
              {t('library.restore')}
            </button>
            <button class="btn btn-bad" onclick={purge}>{t('library.purge')}</button>
          {:else}
            <button class="btn" onclick={() => (dialog = 'playlist')}>
              <ListPlus size={18} />{t('library.to_playlist')}
            </button>
            <button class="btn" onclick={() => (dialog = 'tags')}>{t('library.tags')}</button>
            <button class="btn" onclick={() => (dialog = 'move')}>{t('library.move')}</button>
            <button
              class="btn"
              onclick={() => work(() => ok(api.POST('/api/v1/tracks/analyze', ids())))}
            >
              {t('library.analyze')}
            </button>
            <button class="btn btn-bad" onclick={trash}>
              <Trash2 size={18} />{t('library.trash')}
            </button>
          {/if}
        </div>
      {/if}

      <div class="panel overflow-x-auto">
        <table class="table">
          <thead>
            <tr>
              {#if manager}
                <th class="w-0">
                  <input
                    type="checkbox"
                    class="align-middle"
                    aria-label={t('library.select_all')}
                    checked={all}
                    onchange={() =>
                      all ? chosen.clear() : tracks?.forEach((x) => chosen.add(x.id))}
                  />
                </th>
              {/if}
              {@render head('title', t('track.title'))}
              {@render head('album', t('track.album'), 'max-xl:hidden')}
              {@render head('duration', t('duration'), 'text-right!')}
              <th class="text-right! max-md:hidden">LUFS</th>
              {@render head('added', t('track.added'), 'max-xl:hidden')}
              <th class="w-0"></th>
            </tr>
          </thead>
          <tbody>
            {#each tracks ?? [] as track (track.id)}
              <tr class={chosen.has(track.id) ? 'bg-ink/8' : ''}>
                {#if manager}
                  <td>
                    <input
                      type="checkbox"
                      class="align-middle"
                      aria-label={track.title}
                      checked={chosen.has(track.id)}
                      onchange={() =>
                        chosen.has(track.id) ? chosen.delete(track.id) : chosen.add(track.id)}
                    />
                  </td>
                {/if}
                <td class="max-w-0 min-w-40 md:w-3/5">
                  <button
                    class="flex w-full items-center gap-3 text-left"
                    onclick={() => (open = track)}
                    title={track.path}
                  >
                    <Cover
                      src={track.has_artwork ? `/api/v1/tracks/${track.id}/artwork` : null}
                      seed={track.artist || track.title}
                      size="size-10"
                    />
                    <span class="min-w-0">
                      <span class="block truncate font-medium">{track.title}</span>
                      <span class="hint block truncate">
                        {track.artist || '–'}
                        {#if track.missing}<span class="tag border-warn!">
                            {t('track.missing')}
                          </span>{/if}
                        {#if track.analysis === 'failed'}<span class="tag border-warn!">
                            {t('track.failed')}
                          </span>{:else if track.analysis === 'pending'}<span class="tag">
                            {t('track.pending')}
                          </span>{/if}
                      </span>
                    </span>
                  </button>
                </td>
                <td class="max-w-40 truncate text-soft max-xl:hidden">{track.album}</td>
                <td class="num text-right">{clock(track.duration)}</td>
                <td class="num text-right text-soft max-md:hidden">
                  {track.lufs?.toFixed(1) ?? '–'}
                </td>
                <td class="num whitespace-nowrap text-soft max-xl:hidden">
                  {dateTime(track.added_at)}
                </td>
                <td>
                  <button
                    class="icon-btn"
                    disabled={track.missing}
                    title={t(monitor.track?.id === track.id ? 'listen.stop' : 'listen.here')}
                    aria-label="{t(
                      monitor.track?.id === track.id ? 'listen.stop' : 'listen.here',
                    )}: {track.title}"
                    onclick={() => monitor.toggleTrack(track.id, song(track))}
                  >
                    {#if monitor.track?.id === track.id}<Square size={18} />{:else}<Headphones
                        size={18}
                      />{/if}
                  </button>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
        {#if tracks && !tracks.length}
          <Empty
            text={t(search || filter !== 'all' || folder ? 'library.nothing' : 'library.empty')}
          />
        {/if}
      </div>
      {#if tracks && total > tracks.length}
        <p class="hint text-center">{t('library.shown', { n: tracks.length, total })}</p>
        {#if shown < 500}
          <button class="btn justify-self-center" onclick={() => (shown += 200)}>
            {t('more')}
          </button>
        {/if}
      {/if}
    </div>
  </div>
</div>

{#if dialog === 'folder' || dialog === 'rename'}
  <Dialog
    title={t(dialog === 'folder' ? 'folder.new' : 'folder.rename')}
    onclose={() => (dialog = null)}
  >
    <form class="grid gap-4" onsubmit={submit}>
      <Field label={t('name')}>
        <input class="input" bind:value={text} required maxlength="200" />
      </Field>
      <button class="btn btn-primary justify-self-end">{t('save')}</button>
    </form>
  </Dialog>
{:else if dialog === 'move'}
  <Dialog title={t('library.move_to')} onclose={() => (dialog = null)}>
    <ul class="grid gap-1">
      {#each folders as f (f.path)}
        <li>
          <button class="btn w-full justify-start!" onclick={() => move(f.path)}>
            <Folder size={18} />{f.path || t('library.root')}
          </button>
        </li>
      {/each}
    </ul>
  </Dialog>
{:else if dialog === 'tags'}
  <BulkTags tracks={[...chosen]} onclose={() => (dialog = null)} ondone={load} />
{:else if dialog === 'playlist'}
  <AddToPlaylist
    tracks={[...chosen]}
    onclose={() => (dialog = null)}
    ondone={() => chosen.clear()}
  />
{:else if dialog === 'duplicates'}
  <Duplicates onclose={() => (dialog = null)} />
{/if}
{#if open}
  <TrackDialog track={open} onclose={() => (open = null)} onsaved={load} />
{/if}

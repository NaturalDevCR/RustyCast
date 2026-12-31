<script lang="ts">
  import {
    ArrowUp,
    AudioLines,
    Ban,
    ChevronRight,
    CircleCheck,
    CircleOff,
    Copy as CopyIcon,
    Ellipsis,
    FileText,
    Folder,
    FolderInput,
    FolderOpen,
    FolderPlus,
    FolderUp,
    Headphones,
    ListClock,
    ListMusic,
    ListPlus,
    Lock,
    Music,
    PencilLine,
    RefreshCw,
    RotateCcw,
    ScanSearch,
    Scissors,
    SlidersHorizontal,
    Smile,
    Square,
    Tags,
    ThumbsDown,
    ThumbsUp,
    Trash2,
    TriangleAlert,
    Undo2,
    Upload,
  } from '@lucide/svelte'
  import { tick, untrack } from 'svelte'
  import { SvelteSet } from 'svelte/reactivity'
  import { api, ApiError, ok, type S } from '../lib/api'
  import { monitor } from '../lib/audio.svelte'
  import { DeepWatch } from '../lib/deep.svelte'
  import { bytes, clock, dateTime, song, span } from '../lib/format'
  import { errorText, lang, serverText, t } from '../lib/i18n.svelte'
  import { keyName } from '../lib/keys'
  import { live } from '../lib/live.svelte'
  import { route } from '../lib/route.svelte'
  import { attempt, toasts } from '../lib/toast.svelte'
  import { between, free, join, leaf, limit, movable, parent, trail, tree } from '../lib/tree'
  import { dropped, uploads } from '../lib/upload.svelte'
  import { votes } from '../lib/votes.svelte'
  import { ask } from '../ui/ask.svelte'
  import Cover from '../ui/Cover.svelte'
  import Dialog from '../ui/Dialog.svelte'
  import Empty from '../ui/Empty.svelte'
  import FolderTree from '../ui/FolderTree.svelte'
  import Menu, { type Entry } from '../ui/Menu.svelte'
  import Thumbs from '../ui/Thumbs.svelte'
  import AddToPlaylist from './AddToPlaylist.svelte'
  import BulkMoods from './BulkMoods.svelte'
  import BulkTags from './BulkTags.svelte'
  import DeepCurrent from './DeepCurrent.svelte'
  import Duplicates from './Duplicates.svelte'
  import ImportComments from './ImportComments.svelte'
  import AnalysisStatus from './AnalysisStatus.svelte'
  import FolderStations from './FolderStations.svelte'
  import InPlaylists from './InPlaylists.svelte'
  import Moods from './Moods.svelte'
  import SplitsLink from './splits/SplitsLink.svelte'
  import RenameTracks from './RenameTracks.svelte'
  import TrackFilters, { asQuery, type Filters } from './TrackFilters.svelte'
  import TrackDialog from './TrackDialog.svelte'
  import UploadList from './UploadList.svelte'

  const manager = $derived(live.can('manager'))
  /** Whether somebody manages all stations, and not only some. */
  const everywhere = $derived(
    manager && (live.can('admin') || live.account?.stations == null) && live.stations.size > 0,
  )
  const PAGE = 100
  const VIEWS = {
    all: Music,
    unassigned: CircleOff,
    problems: TriangleAlert,
    liked: ThumbsUp,
    disliked: ThumbsDown,
    trash: Trash2,
    deep_running: AudioLines,
    deep_done: CircleCheck,
    deep_queued: ListClock,
    deep_eligible: ScanSearch,
    deep_excluded: Ban,
  }
  type View = keyof typeof VIEWS

  // The address tells what is open, so that the buttons of the browser work.
  const view = $derived.by(() => {
    const wanted = route.search.get('view') as View | null
    return wanted && wanted in VIEWS ? wanted : null
  })
  const folder = $derived(view ? '' : (route.search.get('folder') ?? ''))
  const show = (path: string) =>
    route.go(path ? `/library?folder=${encodeURIComponent(path)}` : '/library')

  let search = $state('')
  let sort = $state<S['TrackSort']>('title')
  let descending = $state(false)
  let tracks = $state.raw<S['Track'][] | null>(null)
  let total = $state(0)
  /** Why the songs cannot be shown. */
  let failure = $state.raw<unknown>(null)
  /** What was asked for to get the rows that are shown. */
  let answered = ''
  let list = $state.raw<S['Folder'][]>([])
  const found = $derived(tree(list))
  let filters = $state.raw<Filters>({})
  let filtering = $state(false)
  const filtered = $derived(
    filters.bpm_min != null ||
      filters.bpm_max != null ||
      filters.key != null ||
      filters.mood != null,
  )
  const listing = $derived(!view && !search.trim() && !filtered)
  /** Folders are not in sight while songs are searched or filtered. */
  const unfilter = () => {
    search = ''
    filters = {}
  }
  /** In how many playlists the entries are. Without a value, that is not known yet. */
  let connected = $state.raw<Record<string, number>>({})
  /** The entry whose playlists are shown. */
  let linked = $state('')
  const inside = $derived(listing ? (found.get(folder)?.inside ?? []) : [])
  const allowed = $derived(view ? null : limit(found, folder))

  // Entries are selected by a key: `f:` and a path, or `t:` and a number.
  const chosen = new SvelteSet<string>()
  const keys = $derived([
    ...inside.map((b) => `f:${b.path}`),
    ...(tracks ?? []).map((x) => `t:${x.id}`),
  ])
  const folders = $derived([...chosen].filter((k) => k[0] === 'f').map((k) => k.slice(2)))
  const ids = $derived([...chosen].filter((k) => k[0] === 't').map((k) => Number(k.slice(2))))
  /** As they are shown, and not as they were chosen. */
  const ordered = $derived((tracks ?? []).filter((x) => chosen.has(`t:${x.id}`)).map((x) => x.id))
  const several = $derived(manager && view !== 'trash' && !folders.length && ids.length > 1)
  let anchor = $state('')

  let dialog = $state<
    | 'moods'
    | 'song_moods'
    | 'move'
    | 'tags'
    | 'playlist'
    | 'duplicates'
    | 'comments'
    | 'stations'
    | 'names'
    | null
  >(null)
  let open = $state.raw<S['Track'] | null>(null)
  let menu = $state.raw<{ x: number; y: number; entries: Entry[] } | null>(null)
  /** The entry whose name is being changed. */
  let naming = $state('')
  let hovering = $state(false)
  let run = 0

  async function load(more = 0) {
    const mine = ++run
    const wanted = Math.max(PAGE, (tracks?.length ?? 0) + more)
    const query = {
      search,
      ...asQuery(filters),
      ...(view ? { filter: view } : { folder, direct: listing }),
      sort,
      descending,
    }
    const asked = JSON.stringify(query)
    let all: S['Track'][] = []
    let count = 0
    do {
      const part = { ...query, offset: all.length, limit: Math.min(500, wanted - all.length) }
      let page
      try {
        page = await ok(api.GET('/api/v1/tracks', { params: { query: part } }))
      } catch (e) {
        if (mine !== run) return
        // Without an answer, the rows of the same question are still the best there is.
        const offline = e instanceof ApiError && e.code === 'offline'
        if (!offline || !tracks || asked !== answered) fail(e)
        return
      }
      if (mine !== run) return
      all = all.concat(page.tracks)
      count = page.total
      if (!page.tracks.length) break
    } while (all.length < Math.min(wanted, count))
    tracks = all
    total = count
    answered = asked
    failure = null
  }
  /** Takes the songs off the page, and with them whatever would act on them. */
  function fail(why: unknown) {
    // Before the field for a new name goes away, which would save it.
    if (naming.startsWith('t:')) naming = ''
    if (ids.length) {
      dialog = null
      menu = null
    }
    tracks = []
    total = 0
    answered = ''
    failure = why
  }
  const loadFolders = async () => {
    list = await ok(api.GET('/api/v1/folders'))
  }
  const reload = async () => {
    await Promise.all([load(), loadFolders()])
  }

  /** Here the votes are what matters. */
  const rated = $derived(view === 'liked' || view === 'disliked')
  $effect(() => {
    votes.load()
  })
  $effect(() => {
    if (rated) [sort, descending] = ['rating', view === 'liked']
    else if (untrack(() => sort) === 'rating') [sort, descending] = ['title', false]
  })
  async function rate(id: number, vote: S['Vote'] | null) {
    const changed = await votes.rate(id, vote)
    if (changed) tracks = tracks?.map((x) => (x.id === id ? changed : x)) ?? null
  }

  $effect(() => {
    // Another place: nothing of the old one remains.
    void [folder, view]
    tracks = null
    failure = null
    chosen.clear()
    naming = ''
  })
  $effect(() => {
    void [view, sort, descending, live.libraryVersion, folder, filters]
    if (view?.startsWith('deep_')) void activeIds
    const timer = setTimeout(load, search ? 120 : 0)
    return () => clearTimeout(timer)
  })
  $effect(() => {
    void live.libraryVersion
    loadFolders().catch(console.error)
  })
  $effect(() => {
    void [...live.playlists.values()]
    if (view === 'trash' || !tracks) return
    const body = {
      tracks: tracks.map((x) => x.id),
      folders: view ? [] : [folder, ...inside.map((b) => b.path)],
    }
    let gone = false
    // Many changes at once, for example while songs are analyzed, are one question.
    const timer = setTimeout(async () => {
      const answer = await ok(api.POST('/api/v1/library/playlists', { body })).catch(() => null)
      if (gone || !answer) return
      connected = Object.fromEntries([
        ...answer.tracks.map((x) => [`t:${x.track}`, x.playlists.length]),
        ...answer.folders.map((x) => [`f:${x.folder}`, x.playlists.length]),
      ])
    }, 200)
    return () => {
      gone = true
      clearTimeout(timer)
    }
  })
  $effect(() => {
    const here = new Set(keys)
    if (tracks) for (const key of chosen) if (!here.has(key)) chosen.delete(key)
  })
  /** Loads more as soon as the end of the list comes into view. */
  function endless(node: HTMLElement) {
    const observer = new IntersectionObserver(([e]) => e?.isIntersecting && load(200), {
      rootMargin: '600px',
    })
    observer.observe(node)
    return () => observer.disconnect()
  }

  const work = (f: () => Promise<unknown>, done?: string) =>
    attempt(async () => {
      try {
        await f()
        dialog = null
      } finally {
        await reload()
      }
    }, done)

  // ----- Selection
  function select(key: string, e: { shiftKey: boolean; ctrlKey: boolean; metaKey: boolean }) {
    if (e.shiftKey && anchor) {
      if (!e.ctrlKey && !e.metaKey) chosen.clear()
      for (const k of between(keys, anchor, key)) chosen.add(k)
      return
    }
    anchor = key
    if (e.ctrlKey || e.metaKey) return toggle(key)
    chosen.clear()
    chosen.add(key)
  }
  const toggle = (key: string) => (chosen.has(key) ? chosen.delete(key) : chosen.add(key))
  function enter(key: string) {
    if (key[0] === 'f') show(key.slice(2))
    else open = tracks?.find((x) => `t:${x.id}` === key) ?? null
  }
  let touched = false
  function click(e: MouseEvent, key: string) {
    if ((e.target as Element).closest('[data-own]')) return
    // A finger or the keyboard opens at once. The mouse selects first.
    if (e.detail === 0 || (touched && !chosen.size)) enter(key)
    else if (touched) toggle(key)
    else select(key, e)
  }
  const row = (key: string) =>
    document.querySelector<HTMLElement>(`[data-key="${CSS.escape(key)}"]`)

  function press(e: KeyboardEvent) {
    const target = e.target as Element
    if (target.closest('input, select, textarea, dialog, [role=menu]')) return
    const command = e.ctrlKey || e.metaKey
    const act: Record<string, () => void> = {
      ArrowDown: () => step(1, e),
      ArrowUp: () => (e.altKey || e.metaKey ? up() : step(-1, e)),
      Backspace: () => (e.metaKey ? remove() : up()),
      Delete: remove,
      F2: () => {
        if (chosen.size === 1) rename([...chosen][0]!)
        else if (several) dialog = 'names'
      },
      Escape: () => chosen.clear(),
    }
    if (command && e.key === 'a') act.a = () => keys.forEach((k) => chosen.add(k))
    if (command && e.key === 'z' && undo) act.z = back
    const f = act[e.key]
    if (!f || (target.closest('aside') && e.key.startsWith('Arrow'))) return
    e.preventDefault()
    f()
  }
  function step(by: number, e: KeyboardEvent) {
    const from = (document.activeElement?.closest('[data-key]') as HTMLElement | null)?.dataset.key
    const at = keys.indexOf(from ?? anchor)
    const next = keys[Math.max(0, Math.min(keys.length - 1, at + by))]
    if (!next) return
    const start = anchor || next
    select(next, { shiftKey: e.shiftKey, ctrlKey: false, metaKey: false })
    if (e.shiftKey) anchor = start
    row(next)?.querySelector<HTMLElement>('[data-name]')?.focus()
  }
  const up = () => {
    if (!view && folder) show(parent(folder))
  }

  // ----- Moving. The last move can be taken back.
  type Move = { tracks: number[]; folders: string[] }
  /** `false` if not all of it went back, and it has said so itself. */
  let undo = $state.raw<(() => Promise<unknown>) | null>(null)
  const place = (path: string) => leaf(path) || t('library.root')

  async function transfer(what: Move, to: string) {
    const from = new Map<string, number[]>()
    for (const id of what.tracks) {
      const path = tracks?.find((x) => x.id === id)?.path
      if (path === undefined || parent(path) === to) continue
      from.set(parent(path), [...(from.get(parent(path)) ?? []), id])
    }
    const moving = [...from.values()].flat()
    // A folder takes the selected ones inside along.
    const dirs = what.folders.filter((f) => !what.folders.some((o) => f.startsWith(`${o}/`)))
    if (!movable(dirs, to) || !(moving.length + dirs.length)) return
    await work(
      async () => {
        const done: string[] = []
        undo = async () => {
          for (const f of done)
            await ok(
              api.POST('/api/v1/folders/rename', { body: { from: join(to, leaf(f)), to: f } }),
            )
          for (const [folder, ids] of from)
            await ok(api.POST('/api/v1/tracks/move', { body: { tracks: ids, folder } }))
        }
        for (const f of dirs) {
          const body = { from: f, to: join(to, leaf(f)) }
          await ok(api.POST('/api/v1/folders/rename', { body }))
          done.push(f)
        }
        if (moving.length)
          await ok(api.POST('/api/v1/tracks/move', { body: { tracks: moving, folder: to } }))
        chosen.clear()
      },
      t('library.moved', { n: moving.length + dirs.length, folder: place(to) }),
    )
  }
  const back = () => {
    const f = undo
    undo = null
    if (f)
      work(async () => {
        if ((await f()) !== false) toasts.show(t('schedule.undone'))
      })
  }

  // ----- Dragging
  const KIND = 'application/x-rustycast'
  let dragged: Move | null = null
  let badge = $state<HTMLElement>()

  /** What moves when an entry is dragged: the selection, or only the entry. */
  function grab(key: string): (node: HTMLElement) => () => void {
    return (node) => {
      if (!manager || view === 'trash') return () => {}
      node.draggable = true
      const start = (e: DragEvent) => {
        if (naming || !e.dataTransfer) return e.preventDefault()
        if (!keys.includes(key)) dragged = { tracks: [], folders: [key.slice(2)] }
        else {
          if (!chosen.has(key)) select(key, { shiftKey: false, ctrlKey: false, metaKey: false })
          dragged = { tracks: ids, folders }
        }
        const n = dragged.tracks.length + dragged.folders.length
        const only = dragged.folders[0] ?? tracks?.find((x) => x.id === dragged?.tracks[0])?.title
        badge!.textContent = n === 1 && only ? leaf(only) : t('library.items', { n })
        e.dataTransfer.effectAllowed = 'move'
        e.dataTransfer.setData(KIND, '')
        e.dataTransfer.setDragImage(badge!, -12, -8)
      }
      const end = () => (dragged = null)
      node.addEventListener('dragstart', start)
      node.addEventListener('dragend', end)
      return () => {
        node.removeEventListener('dragstart', start)
        node.removeEventListener('dragend', end)
      }
    }
  }
  /** A place for entries of this page and for files of the computer. */
  function target(path: string): (node: HTMLElement) => () => void {
    return (node) => {
      let depth = 0
      const fits = (e: DragEvent) =>
        manager &&
        (dragged
          ? movable(dragged.folders, path) &&
            (dragged.tracks.length === 0 || path !== folder || !!view || !listing)
          : !!e.dataTransfer?.types.includes('Files'))
      const mark = (on: boolean) => node.toggleAttribute('data-over', on)
      const over = (e: DragEvent) => {
        if (!fits(e)) return
        e.preventDefault()
        e.stopPropagation()
        hovering = false
        e.dataTransfer!.dropEffect = dragged ? 'move' : 'copy'
        mark(true)
      }
      const enter = () => void depth++
      const leave = () => {
        if (--depth <= 0) mark(false)
      }
      const drop = async (e: DragEvent) => {
        depth = 0
        mark(false)
        if (!fits(e)) return
        e.preventDefault()
        e.stopPropagation()
        if (dragged) await transfer(dragged, path)
        else uploads.add(await dropped(e.dataTransfer!), path)
      }
      node.addEventListener('dragenter', enter)
      node.addEventListener('dragover', over)
      node.addEventListener('dragleave', leave)
      node.addEventListener('drop', drop)
      return () => {
        node.removeEventListener('dragenter', enter)
        node.removeEventListener('dragover', over)
        node.removeEventListener('dragleave', leave)
        node.removeEventListener('drop', drop)
      }
    }
  }
  function pick(input: HTMLInputElement) {
    const files = [...(input.files ?? [])].map((file) => ({
      file,
      path: file.webkitRelativePath || file.name,
    }))
    uploads.add(files, folder)
    input.value = ''
  }

  // ----- Names
  async function rename(key: string) {
    if (!manager || view === 'trash') return
    if (!keys.includes(key)) show(parent(key.slice(2)))
    await tick()
    chosen.clear()
    chosen.add(key)
    naming = key
  }
  const nameOf = (key: string) =>
    key[0] === 'f' ? leaf(key.slice(2)) : leaf(tracks?.find((x) => `t:${x.id}` === key)?.path ?? '')
  /** Selects the name without its ending. */
  function edit(node: HTMLInputElement) {
    node.focus()
    const dot = naming[0] === 't' ? node.value.lastIndexOf('.') : -1
    node.setSelectionRange(0, dot > 0 ? dot : node.value.length)
  }
  async function named(input: HTMLInputElement, save: boolean) {
    const key = naming
    naming = ''
    const name = input.value.trim()
    if (!key || !save || !name || name === nameOf(key))
      return row(key)?.querySelector<HTMLElement>('[data-name]')?.focus()
    if (key[0] === 'f') {
      const from = key.slice(2)
      const to = join(parent(from), name)
      const body = { from, to }
      if (await work(() => ok(api.POST('/api/v1/folders/rename', { body })))) chosen.add(`f:${to}`)
    } else {
      const params = { path: { track: Number(key.slice(2)) } }
      await work(() => ok(api.PUT('/api/v1/tracks/{track}/name', { params, body: { name } })))
    }
  }
  /** Says which files could not be renamed, and why. `true` if there is none. */
  function kept(names: S['NewName'][]) {
    const failed = names.filter((n) => n.problem)
    const said = failed.slice(0, 5).map((n) => `${leaf(n.from)} (${serverText(n.problem!)})`)
    if (failed.length > said.length) said.push(t('names.more', { n: failed.length - said.length }))
    if (said.length) toasts.show(`${t('tags.failed')}: ${said.join('; ')}`, true)
    return !said.length
  }
  /** Many files have new names. */
  function renamed(names: S['NewName'][], closed: boolean) {
    const done = names.filter((n) => !n.problem && n.from !== n.to)
    toasts.show(t('names.done', { n: done.length }))
    kept(names)
    const back = async () => {
      try {
        return kept(await ok(api.POST('/api/v1/tracks/names/undo', { body: { names: done } })))
      } catch (e) {
        // For another try, unless there is something newer to take back.
        undo ??= back
        throw e
      }
    }
    if (done.length) undo = back
    // After closing, the selection is that of whatever is done now.
    if (!closed) chosen.clear()
    reload()
  }
  async function create() {
    const into = folder
    const name = free(t('folder.new'), found.get(into)?.inside.map((b) => leaf(b.path)) ?? [])
    const path = join(into, name)
    if (view || !listing) show(into)
    unfilter()
    if (await work(() => ok(api.POST('/api/v1/folders', { body: { path } })))) rename(`f:${path}`)
  }

  // ----- Everything else
  async function remove() {
    if (!manager || !chosen.size) return
    if (view === 'trash') return purge()
    const songs = ids
    const dirs = folders
    const n = songs.length + dirs.reduce((sum, f) => sum + (found.get(f)?.total ?? 0), 0)
    if (n && !(await ask(t('library.trash_ask', { n }), t('library.trash')))) return
    await work(async () => {
      if (songs.length) await ok(api.POST('/api/v1/tracks/trash', { body: { tracks: songs } }))
      for (const path of dirs)
        await ok(api.POST('/api/v1/folders/delete', { body: { path, tracks: true } }))
      undo = null
      if (dirs.some((f) => folder === f || folder.startsWith(`${f}/`))) show(parent(dirs[0]!))
    })
  }
  async function purge() {
    const body = { tracks: ids }
    if (await ask(t('library.purge_ask', { n: ids.length }), t('library.purge')))
      await work(() => ok(api.POST('/api/v1/tracks/purge', { body })))
  }

  const queuePath = '/api/v1/modules/deep/queue'
  const deep = new DeepWatch((signal) => (manager ? ok(api.GET(queuePath, { signal })) : null))
  const activeJobs = $derived(new Map((deep.data?.jobs ?? []).map((job) => [job.id, job])))
  const activeIds = $derived([...activeJobs.keys()].join(','))
  const wholeLibrary = $derived(live.can('admin') || live.account?.stations == null)
  let adding = $state(false)
  type Scope = { tracks: number[] } | { folder: string } | { all: true }
  async function enqueue(scope: Scope) {
    if (adding || !deep.data?.ready) return
    const question =
      'tracks' in scope
        ? t('deep.selection', { n: scope.tracks.length })
        : 'folder' in scope
          ? t('deep.folder', { folder: scope.folder })
          : t('deep.all')
    const yes = await ask(question + ' ' + t('deep.eligible'), t('deep.add'))
    if (!yes || adding) return
    adding = true
    await attempt(async () => {
      const { added } = await ok(api.POST(queuePath, { body: scope }))
      toasts.show(added ? t('deep.added', { n: added }) : t('deep.none'))
    })
    adding = false
    deep.refresh()
  }

  /** Makes several songs of a long recording. */
  const divide = (track: number) =>
    attempt(async () => {
      const params = { path: { track } }
      const split = await ok(api.POST('/api/v1/tracks/{track}/split', { params, body: {} }))
      route.go(`/splits/${split.id}`)
    })

  /**
   * The bar appears with the first click, maybe over the track that was clicked. The second one of
   * a double click has to reach the track, and not a button.
   */
  function afterDoubleClick(bar: HTMLElement) {
    bar.style.pointerEvents = 'none'
    const timer = setTimeout(() => (bar.style.pointerEvents = ''), 500)
    return () => clearTimeout(timer)
  }

  /** What can be done with the selection. */
  const actions = $derived.by((): Entry[] => {
    if (!manager || !chosen.size) return []
    const body = { tracks: ids }
    if (view === 'trash')
      return [
        {
          label: t('library.restore'),
          icon: RotateCcw,
          run: () => work(() => ok(api.POST('/api/v1/tracks/restore', { body }))),
        },
        { label: t('library.purge'), icon: Trash2, bad: true, run: purge },
      ]
    const one = chosen.size === 1 ? [...chosen][0]! : null
    const songs = !folders.length
    return [
      { label: t('library.to_playlist'), icon: ListPlus, run: () => (dialog = 'playlist') },
      { label: t('library.move_to'), icon: FolderInput, run: () => (dialog = 'move') },
      ...(one ? [{ label: t('rename'), icon: PencilLine, run: () => rename(one) }] : []),
      ...(several ? [{ label: t('rename'), icon: PencilLine, run: () => (dialog = 'names') }] : []),
      ...(songs
        ? [
            { label: t('library.tags'), icon: Tags, run: () => (dialog = 'tags') },
            { label: t('moods.correct'), icon: Smile, run: () => (dialog = 'song_moods') },
            {
              label: t('library.analyze'),
              icon: ScanSearch,
              run: () => work(() => ok(api.POST('/api/v1/tracks/analyze', { body }))),
            },
            ...(one ? [{ label: t('split'), icon: Scissors, run: () => divide(ids[0]!) }] : []),
          ]
        : []),
      ...(deep.data?.ready && (songs || one)
        ? [
            {
              label: t('deep.title'),
              icon: AudioLines,
              run: () => enqueue(songs ? body : { folder: one!.slice(2) }),
            },
          ]
        : []),
      ...(one && !songs && everywhere
        ? [{ label: t('folder.stations'), icon: Lock, run: () => (dialog = 'stations') }]
        : []),
      { label: t('library.trash'), icon: Trash2, bad: true, run: remove },
    ]
  })
  async function context(e: MouseEvent, key: string) {
    e.preventDefault()
    if (!chosen.has(key)) {
      chosen.clear()
      chosen.add(key)
      anchor = key
    }
    await tick()
    const box = (e.currentTarget as HTMLElement).getBoundingClientRect()
    // The keyboard has no position.
    const [x, y] = e.clientX || e.clientY ? [e.clientX, e.clientY] : [box.left, box.bottom]
    const first = {
      label: t('open'),
      icon: key[0] === 'f' ? FolderOpen : Music,
      run: () => enter(key),
    }
    const lists = { label: t('connections.show'), icon: ListMusic, run: () => (linked = key) }
    const single = chosen.size === 1 && view !== 'trash'
    menu = { x, y, entries: [first, ...(single ? [lists] : []), ...actions] }
  }
  /** In the tree, a folder is not part of the selection until its menu opens. */
  async function treeMenu(e: MouseEvent, path: string) {
    e.preventDefault()
    const [x, y] = [e.clientX, e.clientY]
    if (view || parent(path) !== folder || !listing) {
      unfilter()
      show(parent(path))
      await tick()
    }
    chosen.clear()
    chosen.add(`f:${path}`)
    await tick()
    menu = {
      x,
      y,
      entries: [
        { label: t('open'), icon: FolderOpen, run: () => show(path) },
        { label: t('connections.show'), icon: ListMusic, run: () => (linked = `f:${path}`) },
        ...actions,
      ],
    }
  }

  function order(by: S['TrackSort']) {
    if (sort === by) descending = !descending
    else [sort, descending] = [by, by === 'added' || by === 'rating']
  }
  const names = (stations: number[]) =>
    stations
      .map((s) => live.stations.get(s)?.name)
      .filter(Boolean)
      .join(', ') || '–'
  const count = (n: number) => t('tracks.n', { n })
</script>

<svelte:window onkeydown={press} />

{#snippet head(by: S['TrackSort'], label: string, extra = '')}
  <th class={extra} aria-sort={sort === by ? (descending ? 'descending' : 'ascending') : undefined}>
    <button class="font-medium" onclick={() => order(by)}>
      {label}{sort === by ? (descending ? ' ↓' : ' ↑') : ''}
    </button>
  </th>
{/snippet}

{#snippet detected(value: string, doubtful: boolean)}
  <span class={doubtful ? 'text-soft' : ''}>
    {value}{#if doubtful}<span aria-hidden="true">?</span>
      <span class="sr-only">({t('track.doubtful')})</span>{/if}
  </span>
{/snippet}

{#snippet lists(key: string, label: string, extra = 'max-sm:hidden')}
  {const n = $derived(connected[key])}
  <button
    class="btn btn-quiet num min-w-13 gap-1! px-2! {n ? '' : 'text-soft/60!'} {extra}"
    data-own
    title={t('connections')}
    aria-label="{t('connections')}: {label}{n == null ? '' : ` (${n})`}"
    onclick={() => (linked = key)}
  >
    <ListMusic size={17} />{n ?? ''}
  </button>
{/snippet}

{#snippet check(key: string, label: string)}
  {#if manager}
    <td class="w-0 pr-0!" data-own>
      <input
        type="checkbox"
        class="align-middle {chosen.size
          ? ''
          : 'opacity-0 group-hover:opacity-100 focus-visible:opacity-100 pointer-coarse:opacity-100'}"
        aria-label={label}
        checked={chosen.has(key)}
        onclick={(e) => {
          if (e.shiftKey) select(key, { shiftKey: true, ctrlKey: true, metaKey: false })
          else {
            toggle(key)
            anchor = key
          }
        }}
      />
    </td>
  {/if}
{/snippet}

{#snippet namer(key: string)}
  <input
    class="input min-h-8!"
    aria-label={t('name')}
    value={nameOf(key)}
    maxlength="200"
    data-own
    {@attach edit}
    onkeydown={(e) => {
      e.stopPropagation()
      if (e.key === 'Enter' || e.key === 'Escape') named(e.currentTarget, e.key === 'Enter')
    }}
    onblur={(e) => naming === key && named(e.currentTarget, true)}
  />
{/snippet}

{#snippet more(key: string, label: string)}
  {#if manager}
    <button
      class="icon-btn"
      data-own
      aria-label="{t('actions')}: {label}"
      onclick={(e) => context(e, key)}
    >
      <Ellipsis size={18} />
    </button>
  {/if}
{/snippet}

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="grid gap-5"
  ondragover={(e) => {
    if (!manager || view || !e.dataTransfer?.types.includes('Files')) return
    e.preventDefault()
    hovering = true
  }}
  ondragleave={(e) => !e.currentTarget.contains(e.relatedTarget as Node) && (hovering = false)}
  ondrop={async (e) => {
    hovering = false
    if (!manager || view || dragged || !e.dataTransfer?.types.includes('Files')) return
    e.preventDefault()
    uploads.add(await dropped(e.dataTransfer), folder)
  }}
>
  <header class="flex flex-wrap items-center gap-3">
    <!-- A fixed width to begin with: what is written here must not move the buttons. -->
    <div class="min-w-0 grow basis-60">
      <h1>{t('nav.library')}</h1>
      {#if everywhere || live.can('admin')}
        <AnalysisStatus>
          {#if live.library}
            {count(live.library.tracks)} · {span(live.library.seconds)} · {bytes(
              live.library.bytes,
            )}
            {#if live.library.missing}
              · {t('library.missing', { n: live.library.missing })}{/if}
          {/if}
        </AnalysisStatus>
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
      <SplitsLink />
      {#if deep.data?.ready && view !== 'trash' && (folder || wholeLibrary)}
        <button
          class="btn"
          disabled={adding}
          onclick={() => enqueue(folder ? { folder } : { all: true })}
        >
          <AudioLines size={18} />{t(folder ? 'deep.this_folder' : 'deep.library')}
        </button>
      {/if}
      {#if everywhere || live.can('admin')}
        <button class="btn" onclick={() => (dialog = 'moods')}>
          <Smile size={18} />{t('moods')}
        </button>
      {/if}
      <button class="btn" onclick={() => (dialog = 'duplicates')}>
        <CopyIcon size={18} />{t('duplicates')}
      </button>
      <button class="btn" onclick={() => (dialog = 'comments')}>
        <FileText size={18} />{t('comments.import')}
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

  {#if manager && deep.data && (deep.data.queued || deep.data.running != null)}
    <p class="hint num flex flex-wrap gap-x-3 gap-y-1" role="status">
      <strong>{t('deep.queue')}</strong>
      <span>{t('deep.pending', { n: deep.data.queued })}</span>

      {#if live.can('admin')}<a class="underline" href="/admin/modules">
          {t('admin.modules')}
        </a>{/if}
      {#if deep.error}<span class="text-bad">{errorText(deep.error)}</span>{/if}
    </p>
    <DeepCurrent queue={deep.data} />
  {/if}
  <UploadList />

  <div class="panel grid items-start lg:grid-cols-[15rem_minmax(0,1fr)]">
    <aside
      class="grid content-start gap-3 p-2 max-lg:hidden lg:sticky lg:top-0 lg:max-h-dvh lg:self-stretch lg:overflow-y-auto lg:border-r lg:border-line"
    >
      <nav aria-label={t('folders')}>
        <FolderTree
          root={found.get('')!}
          current={view ? null : folder}
          onpick={show}
          drop={target}
          drag={(path) => grab(`f:${path}`)}
          onmenu={treeMenu}
        />
      </nav>
      <nav class="grid border-t border-line pt-2" aria-label={t('filter')}>
        {@render views()}
      </nav>
    </aside>

    <div
      class="grid min-h-96 min-w-0 content-start {hovering
        ? 'rounded-xl outline-2 -outline-offset-2 outline-accent'
        : ''}"
    >
      <div class="flex flex-wrap items-center gap-2 border-b border-line p-2">
        <button
          class="icon-btn"
          disabled={!!view || !folder}
          aria-label={t('folder.up')}
          title={t('folder.up')}
          onclick={up}
        >
          <ArrowUp size={18} />
        </button>
        <nav
          class="flex min-w-0 grow basis-40 flex-wrap items-center text-sm"
          aria-label={t('folder.path')}
        >
          {#if view}
            <h2 class="px-1.5">{t(`filter.${view}`)}</h2>
            {#if view.startsWith('deep_') && tracks}<span class="hint num ml-2">
                {count(total)}
              </span>{/if}
          {:else}
            {#each trail(folder) as path (path)}
              {#if path}<ChevronRight size={14} class="shrink-0 text-soft" />{/if}
              <button
                class="max-w-52 truncate rounded-md px-1.5 py-1 hover:bg-ink/8 data-over:bg-accent-soft data-over:outline-2 data-over:outline-accent {path ===
                folder
                  ? 'font-semibold'
                  : 'text-soft'}"
                aria-current={path === folder ? 'location' : undefined}
                {@attach target(path)}
                onclick={() => show(path)}
              >
                {place(path)}
              </button>
            {/each}
            {#if allowed}
              <span class="tag ml-2 gap-1" title={t('folder.stations')}>
                <Lock size={12} />{names(allowed)}
              </span>
            {/if}
            {const here = $derived(found.get(folder))}
            {#if here?.total}
              <span class="num hint ml-2 max-sm:hidden">
                {count(here.total)} · {span(here.seconds)}
              </span>
            {/if}
            {@render lists(`f:${folder}`, place(folder), '')}
          {/if}
        </nav>
        {#if undo}
          <button class="btn" onclick={back}><Undo2 size={16} />{t('schedule.undo')}</button>
        {/if}
        {#if manager}
          <button class="btn" onclick={create}><FolderPlus size={18} />{t('folder.new')}</button>
        {/if}
        <input
          type="search"
          class="input grow basis-52 lg:w-60! lg:grow-0"
          placeholder={t('library.search')}
          aria-label={t('library.search')}
          bind:value={search}
        />
        <button
          class="icon-btn {filtered ? 'text-accent' : ''}"
          aria-expanded={filtering}
          aria-label={t(filtered ? 'library.filters_on' : 'library.filters')}
          title={t(filtered ? 'library.filters_on' : 'library.filters')}
          onclick={() => (filtering = !filtering)}
        >
          <SlidersHorizontal size={18} />
        </button>
      </div>
      {#if filtering}<TrackFilters bind:filters />{/if}
      <nav class="flex gap-1 overflow-x-auto border-b border-line p-1 lg:hidden">
        <button
          class="flex min-h-9 shrink-0 items-center gap-2 rounded-lg px-2.5 text-sm {view
            ? 'text-soft'
            : 'bg-ink/8 font-medium'}"
          onclick={() => show('')}
        >
          <Folder size={16} />{t('folders')}
        </button>
        {@render views()}
      </nav>

      <div class="overflow-x-auto" onpointerdown={(e) => (touched = e.pointerType !== 'mouse')}>
        <table class="table select-none">
          <thead>
            <tr>
              {#if manager}
                <th class="w-0 pr-0!">
                  <input
                    type="checkbox"
                    class="align-middle"
                    aria-label={t('library.select_all')}
                    checked={!!keys.length && chosen.size === keys.length}
                    indeterminate={chosen.size > 0 && chosen.size < keys.length}
                    onchange={() =>
                      chosen.size ? chosen.clear() : keys.forEach((k) => chosen.add(k))}
                  />
                </th>
              {/if}
              {@render head('title', t('name'))}
              {@render head('path', t('file'), rated ? 'max-2xl:hidden' : 'max-xl:hidden')}
              {@render head('duration', t('duration'), 'text-right! max-sm:hidden')}
              {@render head('tempo', t('track.bpm'), 'text-right! max-md:hidden')}
              {@render head('key', t('track.key'), 'max-md:hidden')}
              {@render head('energy', t('track.energy'), 'text-right! max-lg:hidden')}
              <th class="text-right! max-md:hidden">LUFS</th>
              {@render head('rating', t('votes'), rated ? '' : 'max-[86rem]:hidden')}
              {@render head('added', t('track.added'), 'max-2xl:hidden')}
              <th class="w-0"></th>
            </tr>
          </thead>
          <tbody>
            {#each inside as b (b.path)}
              {const key = $derived(`f:${b.path}`)}
              <tr
                data-key={key}
                class="group data-over:bg-accent-soft! data-over:outline-2 data-over:-outline-offset-2 data-over:outline-accent {chosen.has(
                  key,
                )
                  ? 'bg-ink/8!'
                  : ''}"
                {@attach target(b.path)}
                {@attach grab(key)}
                onclick={(e) => click(e, key)}
                ondblclick={(e) => !(e.target as Element).closest('[data-own]') && show(b.path)}
                oncontextmenu={(e) => context(e, key)}
              >
                {@render check(key, leaf(b.path))}
                <td class="max-w-0 min-w-40 md:w-1/2">
                  <div class="flex items-center gap-3">
                    <span class="grid size-10 shrink-0 place-items-center rounded-lg bg-ink/6">
                      <Folder size={20} class="fill-accent/25 text-accent" />
                    </span>
                    {#if naming === key}{@render namer(key)}{:else}
                      <button class="min-w-0 grow text-left" data-name>
                        <span class="block truncate font-medium">{leaf(b.path)}</span>
                        <span class="hint flex items-center gap-2 truncate">
                          {count(b.total)}
                          <span class="sm:hidden">· {span(b.seconds)}</span>
                          {#if b.stations}
                            <span class="tag gap-1"><Lock size={11} />{names(b.stations)}</span>
                          {/if}
                        </span>
                      </button>
                    {/if}
                  </div>
                </td>
                <td class="max-xl:hidden"></td>
                <td class="num text-right max-sm:hidden">{b.total ? clock(b.seconds) : '–'}</td>
                <td class="max-md:hidden"></td>
                <td class="max-md:hidden"></td>
                <td class="max-lg:hidden"></td>
                <td class="max-md:hidden"></td>
                <td class="max-[86rem]:hidden"></td>
                <td class="max-2xl:hidden"></td>
                <td class="text-right whitespace-nowrap">
                  {@render lists(key, leaf(b.path))}
                  {@render more(key, leaf(b.path))}
                </td>
              </tr>
            {/each}
            {#each tracks ?? [] as track (track.id)}
              {const key = $derived(`t:${track.id}`)}
              {const playing = $derived(monitor.track?.id === track.id)}
              {const running = $derived(activeJobs.get(track.id))}
              <tr
                data-key={key}
                class="group {chosen.has(key) ? 'bg-ink/8!' : ''}"
                {@attach grab(key)}
                onclick={(e) => click(e, key)}
                ondblclick={(e) => !(e.target as Element).closest('[data-own]') && enter(key)}
                oncontextmenu={(e) => context(e, key)}
              >
                {@render check(key, track.title)}
                <td class="max-w-0 min-w-40 md:w-1/2">
                  <div class="flex items-center gap-3">
                    <Cover
                      src={track.has_artwork ? `/api/v1/tracks/${track.id}/artwork` : null}
                      seed={track.artist || track.title}
                      size="size-10"
                    />
                    {#if naming === key}{@render namer(key)}{:else}
                      <button class="min-w-0 grow text-left" data-name title={track.path}>
                        <span class="flex items-center gap-1.5">
                          <span class="truncate font-medium">{track.title}</span>
                          {#if running}
                            <span class="tag shrink-0 gap-1 bg-accent-soft! text-accent!">
                              <AudioLines size={13} class="motion-safe:animate-pulse" /><span>
                                {t('deep.now')}
                              </span>
                              <span class="num" title={t('deep.estimated')}>
                                ≈{running.percent}%
                              </span>
                            </span>
                          {:else if track.deep && track.deep !== 'eligible' && view !== 'trash'}
                            <span
                              class="tag shrink-0 {track.deep === 'done' ? 'text-good!' : ''}"
                              title={t(`filter.deep_${track.deep}`)}
                            >
                              {t(`deep.badge.${track.deep}`)}
                            </span>
                          {/if}
                        </span>
                        <span class="hint block truncate">
                          {track.artist || '–'}{track.album ? ` · ${track.album}` : ''}
                          {#if track.missing}<span class="tag">{t('track.missing')}</span>{/if}
                          {#if track.analysis === 'failed'}
                            <span class="tag">{t('track.failed')}</span>
                          {:else if track.analysis === 'pending'}
                            <span class="tag">{t('track.pending')}</span>
                          {/if}
                          {#each track.moods.filter((m) => m.has) as mood (mood.id)}
                            <span class="tag mr-1 max-md:hidden">{mood.name}</span>
                          {/each}
                        </span>
                      </button>
                    {/if}
                  </div>
                </td>
                <td class="max-w-0 text-soft {rated ? 'max-2xl:hidden' : 'max-xl:hidden'} xl:w-1/4">
                  <span class="block truncate">{leaf(track.path)}</span>
                  {#if !listing && view !== 'trash'}
                    <button
                      class="block max-w-full truncate text-xs hover:underline"
                      data-own
                      onclick={() => {
                        unfilter()
                        show(parent(track.path))
                      }}
                    >
                      {parent(track.path) || t('library.root')}
                    </button>
                  {/if}
                </td>
                <td class="num text-right max-sm:hidden">{clock(track.duration)}</td>
                <td class="num text-right max-md:hidden">
                  {@render detected(
                    track.tempo.value == null ? '–' : String(Math.round(track.tempo.value)),
                    track.tempo.doubtful,
                  )}
                </td>
                <td class="num whitespace-nowrap max-md:hidden">
                  {@render detected(track.key.value ?? '–', track.key.doubtful)}
                  {#if track.key.value}
                    <span class="block text-xs text-soft">
                      {keyName(track.key.value, lang.code)}
                    </span>
                  {/if}
                </td>
                <td class="num text-right max-lg:hidden">
                  {track.energy.value == null ? '–' : Math.round(track.energy.value)}
                </td>
                <td class="num text-right text-soft max-md:hidden">
                  {track.lufs?.toFixed(1) ?? '–'}
                </td>
                <td class="whitespace-nowrap {rated ? '' : 'max-[86rem]:hidden'}" data-own>
                  <Thumbs
                    vote={votes.mine.get(track.id)}
                    onvote={(v) => rate(track.id, v)}
                    song={track.title}
                    likes={track.likes}
                    dislikes={track.dislikes}
                    disabled={!live.can('operator')}
                  />
                </td>
                <td class="num whitespace-nowrap text-soft max-2xl:hidden">
                  {dateTime(track.added_at)}
                </td>
                <td class="whitespace-nowrap">
                  {#if view !== 'trash'}{@render lists(key, track.title)}{/if}
                  <button
                    class="icon-btn"
                    data-own
                    disabled={track.missing || view === 'trash'}
                    title={t(playing ? 'listen.stop' : 'listen.here')}
                    aria-label="{t(playing ? 'listen.stop' : 'listen.here')}: {track.title}"
                    onclick={() => monitor.toggleTrack(track.id, song(track))}
                  >
                    {#if playing}<Square size={18} />{:else}<Headphones size={18} />{/if}
                  </button>
                  {@render more(key, track.title)}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
        {#if failure}
          <div role="alert">
            <Empty text={failure instanceof ApiError ? errorText(failure) : t('error.unknown')} />
          </div>
        {:else if tracks && !keys.length}
          <Empty
            text={t(
              rated && !search && !filtered
                ? 'votes.none'
                : search || view || filtered
                  ? 'library.nothing'
                  : folder
                    ? 'folder.empty'
                    : 'library.empty',
            )}
          />
        {/if}
      </div>
      {#if tracks && total > tracks.length}
        {#key tracks.length}
          <p class="hint p-4 text-center" {@attach endless}>
            {t('library.shown', { n: tracks.length, total })}
          </p>
        {/key}
      {/if}
      {#if chosen.size}
        <!-- At the end, so that nothing moves between the two clicks of a double click. -->
        <div
          {@attach afterDoubleClick}
          class="sticky z-10 m-3 flex flex-wrap items-center gap-1 rounded-xl border border-line bg-panel p-1.5 text-sm shadow-float {monitor.open
            ? 'bottom-21'
            : 'bottom-3'}"
          role="toolbar"
          aria-label={t('library.selection')}
        >
          <strong class="px-2">{t('library.selected', { n: chosen.size })}</strong>
          {#each actions as a (a.label)}
            <button class="btn btn-quiet px-2.5! {a.bad ? 'btn-bad' : ''}" onclick={a.run}>
              <a.icon size={16} />{a.label}
            </button>
          {/each}
          <button class="btn btn-quiet ml-auto" onclick={() => chosen.clear()}>
            {t('cancel')}
          </button>
        </div>
      {/if}
    </div>
  </div>
</div>
<span
  bind:this={badge}
  class="fixed -top-96 left-0 max-w-72 truncate rounded-lg bg-ink px-3 py-1.5 text-sm font-medium text-bg"
  aria-hidden="true"
></span>

{#snippet views()}
  {#each Object.entries(VIEWS) as [name, Icon] (name)}
    {#if manager || !name.startsWith('deep_')}
      <button
        class="flex min-h-9 shrink-0 items-center gap-2 rounded-lg px-2.5 text-left text-sm whitespace-nowrap lg:whitespace-normal lg:leading-tight {view ===
        name
          ? 'bg-ink/8 font-medium'
          : 'text-soft hover:bg-ink/5 hover:text-ink'}"
        aria-current={view === name ? 'true' : undefined}
        onclick={() => route.go(`/library?view=${name}`)}
      >
        <Icon size={16} class="shrink-0" />{t(`filter.${name as View}`)}
      </button>
    {/if}
  {/each}
{/snippet}

{#if menu}
  {#key menu}
    <Menu {...menu} onclose={() => (menu = null)} />
  {/key}
{/if}
{#if dialog === 'move'}
  <Dialog title={t('library.move_to')} onclose={() => (dialog = null)}>
    <FolderTree
      root={found.get('')!}
      current={folder}
      onpick={(to) =>
        movable(folders, to)
          ? transfer({ tracks: ids, folders }, to)
          : toasts.show(t('folder.not_there'), true)}
    />
  </Dialog>
{:else if dialog === 'names'}
  <RenameTracks tracks={ordered} onclose={() => (dialog = null)} ondone={renamed} />
{:else if dialog === 'tags'}
  <BulkTags tracks={ids} onclose={() => (dialog = null)} ondone={load} />
{:else if dialog === 'moods'}
  <Moods onclose={() => (dialog = null)} />
{:else if dialog === 'song_moods'}
  <BulkMoods tracks={ids} onclose={() => (dialog = null)} ondone={load} />
{:else if dialog === 'playlist'}
  <AddToPlaylist
    tracks={ids}
    {folders}
    onclose={() => (dialog = null)}
    ondone={() => chosen.clear()}
  />
{:else if dialog === 'duplicates'}
  <Duplicates onclose={() => (dialog = null)} />
{:else if dialog === 'comments'}
  <ImportComments onclose={() => (dialog = null)} ondone={load} />
{:else if dialog === 'stations' && folders[0]}
  <FolderStations
    path={folders[0]}
    stations={found.get(folders[0])?.stations ?? null}
    onclose={() => (dialog = null)}
    onsaved={loadFolders}
  />
{/if}
{#if linked}
  {const path = $derived(linked.slice(2))}
  {const song = $derived(tracks?.find((x) => `t:${x.id}` === linked))}
  <InPlaylists
    name={linked[0] === 'f' ? place(path) : (song?.title ?? '')}
    entry={linked[0] === 'f' ? { folder: path } : { track: Number(path) }}
    onclose={() => (linked = '')}
  />
{/if}
{#if open}
  <TrackDialog track={open} onclose={() => (open = null)} onsaved={load} />
{/if}

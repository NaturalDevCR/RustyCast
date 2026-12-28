<script lang="ts">
  import { ChevronDown, ChevronsDownUp, ChevronsUpDown, Pause, Play, Search } from '@lucide/svelte'
  import { untrack } from 'svelte'
  import { SvelteSet } from 'svelte/reactivity'
  import { api, ok, type S } from '../lib/api'
  import { time } from '../lib/format'
  import { t, type Key } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { route } from '../lib/route.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Empty from '../ui/Empty.svelte'
  import { ask } from '../ui/ask.svelte'
  import Grip, { type Place } from '../ui/Grip.svelte'
  import SplitsLink from './splits/SplitsLink.svelte'
  import Found from './downloads/Found.svelte'
  import Row from './downloads/Row.svelte'
  import Watches from './downloads/Watches.svelte'

  const PAGE = 100
  /** The most that one request gives. */
  const MOST = 500
  type View = 'queue' | 'choice' | 'history' | 'watches'
  const views: [View, string, Key][] = [
    ['queue', '/downloads', 'downloads.queue'],
    ['choice', '/downloads/choice', 'downloads.choice'],
    ['history', '/downloads/history', 'downloads.history'],
    ['watches', '/downloads/watches', 'downloads.watches'],
  ]
  const view = $derived<View>(views.find(([, path]) => path === route.path)?.[0] ?? 'queue')

  let list = $state.raw<S['DownloadList'] | null>(null)
  let limit = $state(PAGE)
  let shown = $state<View | null>(null)

  const KEY = 'downloads_collapsed'
  /** Groups that only show their name. This device remembers them. */
  const collapsed = new SvelteSet<number>(JSON.parse(localStorage.getItem(KEY) ?? '[]'))
  function fold(ids: number[], away: boolean) {
    for (const id of ids) {
      collapsed.delete(id)
      if (away) collapsed.add(id)
    }
    // Old ones are gone sooner or later.
    for (const id of [...collapsed].slice(0, -200)) collapsed.delete(id)
    localStorage.setItem(KEY, JSON.stringify([...collapsed]))
  }

  async function read(tab: View, limit: number) {
    // The watched playlists are read there. Only what belongs to all tabs is needed.
    const [view, most] = tab === 'watches' ? (['queue', 1] as const) : [tab, limit]
    const part = (offset: number) => {
      const query = {
        view,
        limit: Math.min(MOST, most - offset),
        offset,
        collapsed: [...collapsed].join(),
      }
      return ok(api.GET('/api/v1/downloads', { params: { query } }))
    }
    const all = await part(0)
    for (let offset = MOST; offset < Math.min(most, all.total); offset += MOST) {
      const next = await part(offset)
      // Between two requests, some can move from one part to the other.
      const known = new Set(all.downloads.map((d) => d.id))
      all.downloads.push(...next.downloads.filter((d) => !known.has(d.id)))
      all.batches.push(...next.batches)
      all.progress.push(...next.progress)
    }
    return all
  }

  let running = false
  let again = false
  /** One request at a time: changes can come faster than answers. */
  async function load() {
    if (running) {
      again = true
      return
    }
    running = true
    do {
      again = false
      const wanted = view
      await attempt(async () => {
        const answer = await read(wanted, limit)
        if (wanted !== view) return
        list = answer
        shown = wanted
        live.choices = answer.choices
      })
    } while (again)
    running = false
  }
  $effect(() => {
    void [view, limit, live.downloadsVersion, live.connections, [...collapsed]]
    untrack(load)
  })
  $effect(() => {
    void view
    limit = PAGE
  })
  $effect(() => {
    void live.downloadsProgress
    // How far something is only matters where it can be seen.
    if (untrack(() => view === 'queue' && !document.hidden)) untrack(load)
  })

  const batches = $derived(new Map(list?.batches.map((b) => [b.id, b])))
  const progress = $derived(new Map(list?.progress.map((p) => [p.id, p.done])))
  /** Whatever refuses this server says so already. */
  const limited = $derived(
    list?.limited.filter((l) => !list?.blocked.some((b) => b.source === l.source)) ?? [],
  )
  /** The downloads of the same batch that follow each other. */
  const groups = $derived.by(() => {
    const found: { key: string; batch: S['Batch']; downloads: S['Download'][] }[] = []
    if (shown !== 'history') {
      for (const batch of batches.values()) {
        const downloads = list!.downloads.filter((d) => d.batch === batch.id)
        // What comes after has not been loaded yet.
        if (!downloads.length && !collapsed.has(batch.id)) break
        found.push({ key: `${batch.id}`, batch, downloads })
      }
      return found
    }
    for (const d of list?.downloads ?? []) {
      const last = found.at(-1)
      if (last?.batch.id === d.batch) last.downloads.push(d)
      else if (batches.has(d.batch))
        found.push({ key: '', batch: batches.get(d.batch)!, downloads: [d] })
    }
    // New ones come first in the history, where a batch can be in several places.
    for (const g of found) g.key = `${g.batch.id} ${g.downloads.at(-1)!.id}`
    return found
  })

  // Another page can bring what to look for.
  let text = $state(route.search.get('search') ?? '')
  let searching = $state(false)
  let found = $state.raw<S['Preview'] | null>(null)
  async function look(e: SubmitEvent) {
    e.preventDefault()
    if (!text.trim() || searching) return
    searching = true
    found = null
    await attempt(
      async () => (found = await ok(api.POST('/api/v1/downloads/preview', { body: { text } }))),
    )
    searching = false
  }
  function added() {
    found = null
    text = ''
    if (view !== 'queue') route.go('/downloads')
  }
  function watched() {
    found = null
    text = ''
    route.go('/downloads/watches')
  }

  const order = $derived(groups.map((g) => g.batch.id))
  const folded = $derived(groups.length > 0 && order.every((id) => collapsed.has(id)))
  const place = (batch: number, to: Place) => {
    const params = { path: { batch } }
    return attempt(() =>
      ok(api.POST('/api/v1/downloads/batches/{batch}/move', { params, body: { to } })),
    )
  }
  const act = (path: '/api/v1/downloads/pause' | '/api/v1/downloads/resume') =>
    attempt(() => ok(api.POST(path)))
  /** Only of this tab: the others of the group are not seen here. */
  const cancel = async (batch: number) => {
    if (view === 'watches') return
    // Somebody may have worked on the parts of a recording.
    const splitting = view === 'queue' && batches.get(batch)?.splitting
    if (splitting && !(await ask(t('downloads.cancel_ask'), t('downloads.cancel_all')))) return
    const params = { path: { batch }, query: { view } }
    return attempt(() => ok(api.POST('/api/v1/downloads/batches/{batch}/cancel', { params })))
  }
  const retry = (batch: number) => {
    const params = { path: { batch } }
    return attempt(() => ok(api.POST('/api/v1/downloads/batches/{batch}/retry', { params })))
  }
</script>

<header class="flex flex-wrap items-center justify-between gap-3">
  <h1 class="grow">{t('nav.downloads')}</h1>
  <SplitsLink />
  {#if list?.paused}
    <button class="btn" onclick={() => act('/api/v1/downloads/resume')}>
      <Play size={18} />{t('downloads.resume')}
    </button>
  {:else if list}
    <button class="btn" onclick={() => act('/api/v1/downloads/pause')}>
      <Pause size={18} />{t('downloads.pause')}
    </button>
  {/if}
</header>

<form class="panel grid gap-2 p-4" onsubmit={look}>
  <div class="flex flex-wrap items-end gap-2">
    <label class="grid grow basis-64 gap-1">
      <span class="label">{t('downloads.box')}</span>
      <input
        class="input"
        type="text"
        bind:value={text}
        placeholder="https://…"
        autocomplete="off"
        autocapitalize="off"
        spellcheck="false"
        enterkeyhint="search"
        maxlength="2000"
      />
    </label>
    <button class="btn btn-primary" aria-disabled={!text.trim() || searching}>
      <Search size={18} />{t('downloads.look')}
    </button>
  </div>
  <p class="hint" role="status">
    {searching ? t('downloads.looking') : t(list?.other_sites ? 'downloads.any' : 'downloads.help')}
  </p>
</form>

{#if found && list}
  {#key found.id}
    <Found
      {found}
      options={list.options}
      onclose={() => (found = null)}
      ondone={added}
      onwatched={watched}
    />
  {/key}
{/if}

{#if list?.paused}
  <p class="rounded-lg bg-warn-soft px-4 py-2 text-sm" role="status">
    {t(`downloads.paused.${list.paused}`)}
  </p>
{:else if list?.queued}
  {#if list.blocked.length}
    <div class="flex flex-wrap items-center gap-3 rounded-lg bg-warn-soft px-4 py-2 text-sm">
      {#each list.blocked as b (b.source)}
        <p>
          {t('downloads.blocked', { site: t(`downloads.site.${b.source}`), time: time(b.until) })}
        </p>
      {/each}
      <button class="underline" onclick={() => act('/api/v1/downloads/resume')}>
        {t('downloads.now')}
      </button>
    </div>
  {/if}
  {#each limited as l (l.source)}
    <p class="panel px-4 py-2 text-sm">
      {t('downloads.limited', { site: t(`downloads.site.${l.source}`), time: time(l.until) })}
    </p>
  {/each}
{/if}

<nav class="tabs" aria-label={t('nav.downloads')}>
  {#each views as [name, href, label] (name)}
    <a {href} aria-current={view === name ? 'page' : undefined}>
      {t(label)}
      {#if name === 'queue' && list?.queued}<span class="num tag">{list.queued}</span>{/if}
      {#if name === 'choice' && list?.choices}<span class="num tag">{list.choices}</span>{/if}
    </a>
  {/each}
</nav>

{#if view === 'watches'}
  <Watches />
{:else if list && shown === view}
  {#if groups.length > 1}
    <button class="btn btn-quiet justify-self-end" onclick={() => fold(order, !folded)}>
      {#if folded}<ChevronsUpDown size={18} />{t('downloads.unfold_all')}
      {:else}<ChevronsDownUp size={18} />{t('downloads.fold_all')}{/if}
    </button>
  {/if}
  <div class="grid gap-6">
    {#each groups as g (g.key)}
      {const away = $derived(collapsed.has(g.batch.id))}
      <section class="panel" data-sort={g.batch.id}>
        <div class="flex flex-wrap items-center gap-x-2 gap-y-1 px-4 py-3">
          {#if view === 'queue' && groups.length > 1}
            <span class="-ml-2">
              <Grip
                id={g.batch.id}
                ids={order}
                label={g.batch.title}
                onmove={(to) => place(g.batch.id, to)}
              />
            </span>
          {/if}
          <div class="min-w-0 grow basis-40">
            <h2>
              <button
                class="flex w-full items-center gap-2 text-left"
                aria-expanded={!away}
                onclick={() => fold([g.batch.id], !away)}
              >
                <ChevronDown
                  size={18}
                  class="shrink-0 text-soft transition-transform {away ? '-rotate-90' : ''}"
                />
                <span class="min-w-0 truncate">{g.batch.title}</span>
                {#if g.batch.watch}<span class="tag">{t('watch.tag')}</span>{/if}
              </button>
            </h2>
            <p class="hint truncate pl-6.5">
              {g.batch.folder || t('library.root')} · {g.batch.created_by}{g.batch.total > 1
                ? ` · ${t('downloads.of', { n: g.batch.finished, total: g.batch.total })}`
                : ''}
            </p>
            {#if away && g.batch.total > 1}
              <div
                class="mt-1.5 ml-6.5 h-1 overflow-hidden rounded-full bg-line"
                aria-hidden="true"
              >
                <div
                  class="h-full bg-accent"
                  style:width="{(g.batch.finished / g.batch.total) * 100}%"
                ></div>
              </div>
            {/if}
          </div>
          {#if view !== 'history'}
            <button
              class="btn"
              aria-label="{t('downloads.cancel_all')}: {g.batch.title}"
              onclick={() => cancel(g.batch.id)}
            >
              {t('downloads.cancel_all')}
            </button>
          {:else if g.batch.failed > 1}
            <button
              class="btn"
              aria-label="{t('downloads.retry_all')}: {g.batch.title}"
              onclick={() => retry(g.batch.id)}
            >
              {t('downloads.retry_all')}
            </button>
          {/if}
        </div>
        {#if !away}
          {const waiting = $derived(
            g.downloads.filter((d) => d.state === 'queued').map((d) => d.id),
          )}
          <ul>
            {#each g.downloads as d (d.id)}
              <Row download={d} done={progress.get(d.id)} {waiting} />
            {/each}
          </ul>
        {/if}
      </section>
    {:else}
      <section class="panel"><Empty text={t(`downloads.empty.${view}`)} /></section>
    {/each}
  </div>
  {#if list.total > list.downloads.length}
    <button class="btn justify-self-center" onclick={() => (limit += PAGE)}>
      {t('downloads.more', { n: list.total - list.downloads.length })}
    </button>
  {/if}
{/if}

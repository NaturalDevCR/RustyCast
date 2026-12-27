<script lang="ts">
  import { Pause, Play, Search } from '@lucide/svelte'
  import { untrack } from 'svelte'
  import { api, ok, type S } from '../lib/api'
  import { time } from '../lib/format'
  import { t, type Key } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { route } from '../lib/route.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Empty from '../ui/Empty.svelte'
  import Found from './downloads/Found.svelte'
  import Row from './downloads/Row.svelte'

  const PAGE = 100
  type View = 'queue' | 'history'
  const views: [View, string, Key][] = [
    ['queue', '/downloads', 'downloads.queue'],
    ['history', '/downloads/history', 'downloads.history'],
  ]
  const view = $derived<View>(route.path === '/downloads/history' ? 'history' : 'queue')

  let list = $state.raw<S['DownloadList'] | null>(null)
  let limit = $state(PAGE)
  let shown = $state<View | null>(null)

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
      const query = { view: wanted, limit }
      await attempt(async () => {
        const answer = await ok(api.GET('/api/v1/downloads', { params: { query } }))
        if (wanted !== view) return
        list = answer
        shown = wanted
      })
    } while (again)
    running = false
  }
  $effect(() => {
    void [view, limit, live.downloadsVersion, live.connections]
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
  /** The downloads of the same batch that follow each other. */
  const groups = $derived.by(() => {
    const found: { batch: S['Batch']; downloads: S['Download'][] }[] = []
    for (const d of list?.downloads ?? []) {
      const last = found.at(-1)
      if (last?.batch.id === d.batch) last.downloads.push(d)
      else if (batches.has(d.batch)) found.push({ batch: batches.get(d.batch)!, downloads: [d] })
    }
    return found
  })

  let text = $state('')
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

  const act = (path: '/api/v1/downloads/pause' | '/api/v1/downloads/resume') =>
    attempt(() => ok(api.POST(path)))
  const batch = (id: number, what: 'cancel' | 'retry') =>
    attempt(() =>
      ok(
        api.POST(`/api/v1/downloads/batches/{batch}/${what}`, { params: { path: { batch: id } } }),
      ),
    )
</script>

<header class="flex flex-wrap items-center justify-between gap-3">
  <h1>{t('nav.downloads')}</h1>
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
    <Found {found} options={list.options} onclose={() => (found = null)} ondone={added} />
  {/key}
{/if}

{#if list?.paused}
  <p class="rounded-lg bg-warn-soft px-4 py-2 text-sm" role="status">
    {t(`downloads.paused.${list.paused}`)}
  </p>
{:else if list?.blocked_until && list.queued}
  <p class="flex flex-wrap items-center gap-3 rounded-lg bg-warn-soft px-4 py-2 text-sm">
    {t('downloads.blocked', { time: time(list.blocked_until) })}
    <button class="underline" onclick={() => act('/api/v1/downloads/resume')}>
      {t('downloads.now')}
    </button>
  </p>
{/if}

<nav class="tabs" aria-label={t('nav.downloads')}>
  {#each views as [name, href, label] (name)}
    <a {href} aria-current={view === name ? 'page' : undefined}>
      {t(label)}
      {#if name === 'queue' && list?.queued}<span class="num tag">{list.queued}</span>{/if}
    </a>
  {/each}
</nav>

{#if list && shown === view}
  {#each groups as g (`${g.batch.id} ${g.downloads[0]!.id}`)}
    <section class="panel">
      <div class="flex flex-wrap items-center gap-x-3 gap-y-1 px-4 py-3">
        <div class="min-w-0 grow basis-56">
          <h2 class="truncate">{g.batch.title}</h2>
          <p class="hint truncate">
            {g.batch.folder || t('library.root')} · {g.batch.created_by}{g.batch.total > 1
              ? ` · ${t('downloads.of', { n: g.batch.finished, total: g.batch.total })}`
              : ''}
          </p>
        </div>
        {#if view === 'queue'}
          <button
            class="btn"
            aria-label="{t('downloads.cancel_all')}: {g.batch.title}"
            onclick={() => batch(g.batch.id, 'cancel')}
          >
            {t('downloads.cancel_all')}
          </button>
        {:else if g.batch.failed > 1}
          <button
            class="btn"
            aria-label="{t('downloads.retry_all')}: {g.batch.title}"
            onclick={() => batch(g.batch.id, 'retry')}
          >
            {t('downloads.retry_all')}
          </button>
        {/if}
      </div>
      <ul>
        {#each g.downloads as d (d.id)}
          <Row download={d} done={progress.get(d.id)} />
        {/each}
      </ul>
    </section>
  {:else}
    <section class="panel"><Empty text={t(`downloads.empty.${view}`)} /></section>
  {/each}
  {#if list.total > list.downloads.length && limit < 500}
    <button class="btn justify-self-center" onclick={() => (limit += PAGE)}>
      {t('downloads.more', { n: list.total - list.downloads.length })}
    </button>
  {/if}
{/if}

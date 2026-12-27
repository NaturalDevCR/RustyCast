<script lang="ts">
  import { Pause, Pencil, Play, RefreshCw, Trash2, UserCheck } from '@lucide/svelte'
  import { untrack } from 'svelte'
  import { api, ok, type S } from '../../lib/api'
  import { dateTime } from '../../lib/format'
  import { t } from '../../lib/i18n.svelte'
  import { live } from '../../lib/live.svelte'
  import { attempt } from '../../lib/toast.svelte'
  import { ask } from '../../ui/ask.svelte'
  import Empty from '../../ui/Empty.svelte'
  import WatchDialog from './WatchDialog.svelte'

  let list = $state.raw<S['WatchStatus'][] | null>(null)
  let editing = $state.raw<S['WatchStatus'] | null>(null)

  let asked = 0
  async function load() {
    const mine = ++asked
    await attempt(async () => {
      const answer = await ok(api.GET('/api/v1/downloads/watches'))
      if (mine === asked) list = answer
    })
  }
  $effect(() => {
    void [live.downloadsVersion, live.connections]
    untrack(load)
  })

  const params = (w: S['WatchStatus']) => ({ path: { watch: w.id } })
  const change = (w: S['WatchStatus'], body: S['WatchChange']) =>
    attempt(() =>
      ok(api.PATCH('/api/v1/downloads/watches/{watch}', { params: params(w), body })),
    ).then(load)
  const check = (w: S['WatchStatus']) =>
    attempt(() =>
      ok(api.POST('/api/v1/downloads/watches/{watch}/check', { params: params(w) })),
    ).then(load)
  async function remove(w: S['WatchStatus']) {
    if (!(await ask(t('watch.delete.ask', { title: w.title }), t('watch.delete')))) return
    await attempt(() => ok(api.DELETE('/api/v1/downloads/watches/{watch}', { params: params(w) })))
    await load()
    document.querySelector<HTMLElement>('.tabs [aria-current]')?.focus()
  }
</script>

{#if list}
  {#each list as w (w.id)}
    <section class="panel flex flex-wrap items-center gap-x-3 gap-y-2 px-4 py-3">
      <div class="min-w-0 grow basis-64">
        <h2 class="truncate">
          <a class="hover:underline" href={w.link} target="_blank" rel="noopener noreferrer">
            {w.title}
          </a>
        </h2>
        <p class="hint">
          {t(`downloads.site.${w.source}`)} · {t('watch.songs', { n: w.songs })} ·
          {w.options.folder || t('library.root')}{w.owner ? ` · ${w.owner}` : ''}
        </p>
        {#if w.paused}
          <p class="text-sm {w.paused === 'person' ? 'text-soft' : 'text-bad'}">
            {t(`watch.paused.${w.paused}`)}
          </p>
        {:else}
          <p class="hint">
            {t(`watch.every.${w.every as 6 | 12 | 24 | 168}`)} ·
            {#if w.checking}
              {t('watch.checking')}
            {:else}
              {t('watch.times', { last: dateTime(w.checked_at), next: dateTime(w.next_at) })}
            {/if}
          </p>
          {#if w.error}
            <p class="text-sm text-bad">{t(`downloads.error.${w.error}`)}</p>
            {#if w.message}
              <details>
                <summary class="hint">{t('module.details')}</summary>
                <p class="hint break-words" lang="en">{w.message}</p>
              </details>
            {/if}
          {/if}
        {/if}
      </div>
      {#if w.incomplete}
        <span class="tag" title={t('watch.incomplete.help')}>{t('watch.incomplete')}</span>
      {/if}
      <div class="flex flex-wrap items-center gap-1">
        {#if live.can('admin') && w.owner !== live.account?.name}
          <button
            class="btn"
            title={t('watch.take_over.help')}
            aria-label="{t('watch.take_over')}: {w.title}"
            onclick={() =>
              change(w, {
                take_over: true,
                paused: w.paused && w.paused !== 'person' ? false : null,
              })}
          >
            <UserCheck size={18} />{t('watch.take_over')}
          </button>
        {/if}
        {#if w.paused}
          <button
            class="btn"
            aria-label="{t('watch.resume')}: {w.title}"
            onclick={() => change(w, { paused: false })}
          >
            <Play size={18} />{t('watch.resume')}
          </button>
        {:else}
          <button
            class="btn"
            aria-label="{t('watch.check')}: {w.title}"
            aria-disabled={w.checking}
            onclick={() => !w.checking && check(w)}
          >
            <RefreshCw size={18} />{t('watch.check')}
          </button>
          <button
            class="icon-btn"
            title={t('watch.pause')}
            aria-label="{t('watch.pause')}: {w.title}"
            onclick={() => change(w, { paused: true })}
          >
            <Pause size={18} />
          </button>
        {/if}
        <button
          class="icon-btn"
          title={t('watch.edit')}
          aria-label="{t('watch.edit')}: {w.title}"
          onclick={() => (editing = w)}
        >
          <Pencil size={18} />
        </button>
        <button
          class="icon-btn"
          title={t('watch.delete')}
          aria-label="{t('watch.delete')}: {w.title}"
          onclick={() => remove(w)}
        >
          <Trash2 size={18} />
        </button>
      </div>
    </section>
  {:else}
    <section class="panel"><Empty text={t('downloads.empty.watches')} /></section>
  {/each}
{/if}

{#if editing}
  <WatchDialog
    watch={editing}
    options={editing.options}
    onclose={() => (editing = null)}
    ondone={() => {
      editing = null
      load()
    }}
  />
{/if}

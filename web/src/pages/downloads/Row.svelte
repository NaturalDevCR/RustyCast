<script lang="ts">
  import { RotateCw, Scissors, X } from '@lucide/svelte'
  import { api, ok, type S } from '../../lib/api'
  import { clock, dateTime, song, time } from '../../lib/format'
  import { t } from '../../lib/i18n.svelte'
  import { attempt } from '../../lib/toast.svelte'
  import { ask } from '../../ui/ask.svelte'
  import Grip from '../../ui/Grip.svelte'
  import Choice from './Choice.svelte'
  import Cover from '../../ui/Cover.svelte'

  let {
    download: d,
    done,
    waiting = [],
  }: {
    download: S['Download']
    done?: number
    /** Those of the group that have not begun, whose order can change. */
    waiting?: number[]
  } = $props()

  // What was skipped is in the library already, so nothing there got the names written by hand.
  const name = $derived(d.state === 'skipped' ? d.song : (d.names ?? d.song))
  const over = $derived(!!d.finished_at)
  const asks = $derived(d.state === 'needs_choice')
  // Whatever was downloaded for it, somebody may know something better.
  const open = $derived(
    d.state === 'failed' && (d.song.source === 'spotify' || d.song.source === 'deezer'),
  )
  const params = $derived({ params: { path: { download: d.id } } })
  async function cancel() {
    // Somebody may have worked on its parts.
    if (d.state === 'splitting' && !(await ask(t('split.discard_file_ask'), t('split.discard')))) {
      return
    }
    await act('/api/v1/downloads/{download}/cancel')
  }
  let row = $state<HTMLElement>()
  /** The row goes away, so whoever uses the keyboard goes on with the next one. */
  function move() {
    if (!row?.contains(document.activeElement)) return
    const next = row.nextElementSibling ?? row.previousElementSibling
    const to = next?.querySelector<HTMLElement>('button')
    ;(to ?? document.querySelector<HTMLElement>('.tabs [aria-current]'))?.focus()
  }
  async function act(
    path: '/api/v1/downloads/{download}/cancel' | '/api/v1/downloads/{download}/retry',
  ) {
    if (await attempt(() => ok(api.POST(path, params)))) move()
  }
</script>

<li
  bind:this={row}
  data-sort={d.id}
  class="flex flex-wrap items-center gap-x-3 gap-y-2 border-t border-line px-4 py-2"
>
  {#if d.state === 'queued' && waiting.length > 1}
    <span class="-ml-2">
      <Grip
        id={d.id}
        ids={waiting}
        label={song(name)}
        onmove={(to) =>
          attempt(() =>
            ok(api.POST('/api/v1/downloads/{download}/move', { ...params, body: { to } })),
          )}
      />
    </span>
  {/if}
  <Cover
    src={d.has_artwork ? `/api/v1/tracks/${d.track}/artwork` : null}
    seed={name.artist || name.title}
  />
  <div class="min-w-0 grow basis-24">
    <p class="truncate font-medium">{name.title || d.song.url}</p>
    <p class="hint truncate">
      {name.artist || '–'}{asks && d.song.duration ? ` · ${clock(d.song.duration)}` : ''}
    </p>
    {#if d.error}
      <p class="text-sm {over ? 'text-bad' : 'text-soft'}">
        {asks ? t('downloads.asks') : t(`downloads.error.${d.error}`)}
        {#if !over && d.retry_at}{t('downloads.again_at', { time: time(d.retry_at) })}{/if}
      </p>
      {#if d.message && !asks}
        <details>
          <summary class="hint">{t('module.details')}</summary>
          <p class="hint break-words" lang="en">{d.message}</p>
        </details>
      {/if}
    {/if}
    {#if d.state === 'downloading'}
      <span class="mt-1.5 block h-1.5 overflow-hidden rounded-full bg-line" aria-hidden="true">
        <span class="block h-full bg-accent" style:width="{(done ?? 0) * 100}%"></span>
      </span>
    {/if}
  </div>
  <span
    class="tag {d.state === 'done'
      ? 'text-good!'
      : d.state === 'failed'
        ? 'text-bad!'
        : d.state === 'queued'
          ? 'max-sm:hidden'
          : ''}"
  >
    {t(`downloads.state.${d.state}`)}{d.state === 'downloading' && done != null
      ? ` ${Math.round(done * 100)} %`
      : ''}
  </span>
  {#if d.state === 'splitting' && d.split}
    <a class="btn" href="/splits/{d.split}"><Scissors size={18} />{t('downloads.see_parts')}</a>
  {/if}
  {#if over}<span class="num hint">{dateTime(d.finished_at)}</span>{/if}
  {#if !over}
    <button
      class="icon-btn"
      onclick={cancel}
      title={t('cancel')}
      aria-label="{t('cancel')}: {song(name)}"
    >
      <X size={18} />
    </button>
  {:else if d.state === 'failed' || d.state === 'cancelled'}
    <button
      class="icon-btn"
      onclick={() => act('/api/v1/downloads/{download}/retry')}
      title={t('downloads.retry')}
      aria-label="{t('downloads.retry')}: {song(name)}"
    >
      <RotateCw size={18} />
    </button>
  {/if}
  {#if asks}
    <Choice download={d} onchosen={move} />
  {:else if open}
    <details class="basis-full">
      <summary class="hint">{t('downloads.other')}</summary>
      <Choice download={d} onchosen={move} />
    </details>
  {/if}
</li>

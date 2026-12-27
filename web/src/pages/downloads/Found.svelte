<script lang="ts">
  import { Download, ExternalLink, Eye, PencilLine, X } from '@lucide/svelte'
  import { SvelteSet } from 'svelte/reactivity'
  import { tick, untrack } from 'svelte'
  import { api, ok, type S } from '../../lib/api'
  import { clock, song } from '../../lib/format'
  import { t } from '../../lib/i18n.svelte'
  import { attempt } from '../../lib/toast.svelte'
  import Field from '../../ui/Field.svelte'
  import Options from './Options.svelte'
  import Splitting from './Splitting.svelte'
  import WatchDialog from './WatchDialog.svelte'

  let {
    found,
    options: last,
    onclose,
    ondone,
    onwatched,
  }: {
    found: S['Preview']
    /** The last ones of this account. */
    options: S['DownloadOptions']
    onclose: () => void
    ondone: () => void
    onwatched: () => void
  } = $props()

  // The playlist belongs to the songs before.
  let options = $state(
    untrack(() => ({ ...last, playlist: null }) as Required<S['DownloadOptions']>),
  )
  const list = $derived(found.kind === 'album' || found.kind === 'playlist')
  // Of a search, one song is wanted. Of a list, all that are not there.
  const chosen = new SvelteSet<number>(
    untrack(() => {
      const all = found.songs.flatMap((s, i) => (s.track == null ? [i] : []))
      return found.kind ? all : []
    }),
  )
  const known = $derived(found.songs.filter((s) => s.track != null).length)
  const toggle = (i: number) => (chosen.has(i) ? chosen.delete(i) : chosen.add(i))
  function all() {
    if (chosen.size === found.songs.length) chosen.clear()
    else found.songs.forEach((_, i) => chosen.add(i))
  }

  /** Better names, by place. */
  const names = $state<Record<number, { title: string; artist: string }>>({})
  let editing = $state<number | null>(null)
  let titleField = $state<HTMLInputElement>()
  function correct(i: number) {
    const { title, artist } = found.songs[i]!
    names[i] ??= { title, artist }
    editing = editing === i ? null : i
  }
  /** Those that somebody really changed. */
  const given = (songs: number[]) =>
    songs.flatMap((i) => {
      const [now, before] = [names[i], found.songs[i]!]
      const same = !now || (now.title === before.title && now.artist === before.artist)
      return same ? [] : [{ song: i, title: now.title, artist: now.artist }]
    })

  let sending = $state(false)
  let watching = $state(false)
  async function download() {
    if (!chosen.size || sending) return
    const songs = [...chosen].sort((a, b) => a - b)
    const corrected = given(songs)
    // The server would refuse it without saying which song it is.
    const untitled = corrected.find((n) => !n.title.trim())
    if (untitled) {
      editing = untitled.song
      await tick()
      titleField?.focus()
      return
    }
    sending = true
    const body = { preview: found.id, songs, names: corrected, options }
    const worked = await attempt(
      () => ok(api.POST('/api/v1/downloads', { body })),
      t('downloads.added', { n: songs.length }),
    )
    sending = false
    if (worked) ondone()
  }
</script>

<section class="panel" aria-label={t('downloads.found')}>
  <div class="flex items-start gap-3 px-4 py-3">
    <div class="min-w-0 grow">
      <h2 class="break-words">{found.title || song(found.songs[0]!)}</h2>
      <p class="hint">
        {t('downloads.songs', { n: found.songs.length })}
        {#if found.total}
          {t('downloads.of_total', { total: found.total })}
        {/if}
        {#if known}· {t('downloads.known', { n: known })}{/if}
        {#if found.left_out}· {t('downloads.left_out', { n: found.left_out })}{/if}
      </p>
      {#if found.source === 'spotify' || found.source === 'deezer'}
        <p class="hint">
          {t('downloads.by_name')}
          {#if found.source === 'spotify' && found.incomplete}{t('downloads.spotify_part')}{/if}
        </p>
      {/if}
    </div>
    <button class="icon-btn" onclick={onclose} aria-label={t('close')}><X size={20} /></button>
  </div>
  {#if found.songs.length > 1}
    <label class="flex min-h-10 items-center gap-3 border-t border-line px-4 text-sm font-medium">
      <input
        type="checkbox"
        checked={chosen.size === found.songs.length}
        indeterminate={chosen.size > 0 && chosen.size < found.songs.length}
        onchange={all}
      />
      {t('downloads.all')}
    </label>
  {/if}
  <ul class="max-h-[28rem] overflow-y-auto border-y border-line">
    {#each found.songs as s, i (i)}
      {const shown = $derived(names[i] ?? s)}
      {const called = $derived(song({ artist: shown.artist, title: shown.title || s.url }))}
      <li class="flex flex-wrap items-center gap-1 not-first:border-t not-first:border-line">
        <label class="flex min-h-11 min-w-0 grow basis-0 items-center gap-3 py-1.5 pl-4">
          <input type="checkbox" checked={chosen.has(i)} onchange={() => toggle(i)} />
          <span class="min-w-0 grow">
            <span class="block truncate text-sm font-medium">{shown.title || s.url}</span>
            <span class="hint block truncate">
              {shown.artist || '–'}{s.album ? ` · ${s.album}` : ''}
            </span>
          </span>
          {#if s.parts}
            <span class="tag">{t('downloads.parts', { n: s.parts })}</span>
          {/if}
          {#if s.track != null}<span class="tag">{t('downloads.in_library')}</span>{/if}
          <span class="num hint">{clock(s.duration)}</span>
        </label>
        <button
          class="icon-btn"
          aria-expanded={editing === i}
          aria-label="{t('downloads.correct')}: {called}"
          title={t('downloads.correct')}
          onclick={() => correct(i)}
        >
          <PencilLine size={16} />
        </button>
        <a
          class="icon-btn mr-2"
          href={s.url}
          target="_blank"
          rel="noreferrer"
          aria-label="{t('downloads.open')}: {called}"
          title={t('downloads.open')}
        >
          <ExternalLink size={16} />
        </a>
        {#if editing === i && names[i]}
          {const untitled = $derived(!names[i].title.trim())}
          <div class="grid basis-full gap-3 px-4 pb-3 sm:grid-cols-2">
            <Field label={t('track.title')}>
              <input
                class="input"
                bind:this={titleField}
                bind:value={names[i].title}
                maxlength="500"
                required
                aria-invalid={untitled}
                aria-describedby={untitled ? 'untitled' : undefined}
              />
            </Field>
            <Field label={t('track.artist')}>
              <input class="input" bind:value={names[i].artist} maxlength="500" />
            </Field>
            {#if untitled}
              <p id="untitled" class="text-sm text-bad sm:col-span-2">
                {t('downloads.needs_title')}
              </p>
            {/if}
          </div>
        {/if}
      </li>
    {/each}
  </ul>
  <div class="grid gap-4 p-4">
    <Options bind:options {list} />
    <Splitting bind:split={options.split} name={options.name} />
    <p class="hint">{t('downloads.rights')}</p>
    <div class="flex flex-wrap gap-2">
      <button class="btn btn-primary" aria-disabled={!chosen.size || sending} onclick={download}>
        <Download size={18} />{t('downloads.download', { n: chosen.size })}
      </button>
      {#if found.kind === 'playlist'}
        <button class="btn" onclick={() => (watching = true)}>
          <Eye size={18} />{t('watch.new')}
        </button>
      {/if}
    </div>
  </div>
</section>

{#if watching}
  <WatchDialog {found} {options} onclose={() => (watching = false)} ondone={onwatched} />
{/if}

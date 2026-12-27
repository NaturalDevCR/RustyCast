<script lang="ts">
  import {
    ArrowLeftRight,
    Check as CheckIcon,
    Folder,
    Pause,
    Play,
    RotateCw,
    Scissors,
    SquareSplitVertical,
    Trash2,
    Unlink2,
  } from '@lucide/svelte'
  import { onDestroy, untrack } from 'svelte'
  import { api, ApiError, ok, type S } from '../lib/api'
  import { monitor } from '../lib/audio.svelte'
  import {
    end,
    join,
    move,
    readTime,
    split as divide,
    splittable,
    swap,
    writeTime,
    type Part,
  } from '../lib/cuts'
  import { clock, dateTime } from '../lib/format'
  import { errorText, t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { route } from '../lib/route.svelte'
  import { attempt, toasts } from '../lib/toast.svelte'
  import { ask } from '../ui/ask.svelte'
  import Check from '../ui/Check.svelte'
  import Field from '../ui/Field.svelte'
  import Options from './downloads/Options.svelte'
  import Method from './splits/Method.svelte'
  import SplitState from './splits/SplitState.svelte'
  import Timeline from './splits/Timeline.svelte'

  let { id }: { id: number } = $props()
  const params = $derived({ path: { split: id } })

  /** As the server has it. */
  let split = $state.raw<S['SplitView'] | null>(null)
  let gone = $state(false)
  // As it is on the screen.
  let parts = $state.raw<Part[]>([])
  let options = $state<Required<S['SplitOptions']>>()
  /** Somebody has changed the parts, and would lose that with another search. */
  let touched = $state(false)
  /** What the server says about the last change. */
  let problem = $state('')
  /** Counts the changes, and which of them the server has. */
  let changes = $state(0)
  let sent = $state(0)
  let saving = $state(false)
  let busy = $state(false)

  const editable = $derived(!!split?.editable)
  const duration = $derived(split?.duration ?? 0)
  const chosen = $derived(parts.filter((p) => p.selected).length)
  const working = $derived.by(() => {
    const state = split?.state
    return state === 'measuring' || state === 'queued' || state === 'cutting' ? state : null
  })

  function take(answer: S['SplitView'], all = true) {
    split = answer
    if (!all) return
    parts = answer.parts.map(({ start, title, artist, selected, known, track }) => {
      return { start, title, artist, selected, known, track }
    })
    options = answer.options as Required<S['SplitOptions']>
    sent = changes
    problem = ''
  }
  async function load() {
    try {
      const answer = await ok(
        api.GET('/api/v1/splits/{split}', { params: { path: { split: id } } }),
      )
      // What is being written here is newer. If somebody else has changed something, that ends.
      if (split && answer.version < split.version) return
      const same = answer.version === split?.version
      if (!same && changes !== sent) return
      // Creating and measuring are the first two versions.
      if (!split) touched = answer.version > 2
      take(answer, !same)
    } catch (e) {
      if (e instanceof ApiError && e.code === 'not_found') gone = true
      else throw e
    }
  }
  $effect(() => {
    void [live.splitsVersion, live.connections, id]
    untrack(() => attempt(load))
  })

  // ----- Changes are saved by themselves.
  let timer = 0
  function changed() {
    changes++
    clearTimeout(timer)
    timer = window.setTimeout(save, 600)
  }
  /** `true` if the server has everything. */
  async function save(): Promise<boolean> {
    clearTimeout(timer)
    while (saving) await new Promise((r) => setTimeout(r, 50))
    if (!split || !options || sent === changes) return !problem
    saving = true
    const upTo = changes
    try {
      const body = {
        version: split.version,
        parts: parts.map(({ start, title, artist, selected }) => {
          return { start, title, artist, selected }
        }),
        options: $state.snapshot(options),
      }
      const answer = await ok(api.PATCH('/api/v1/splits/{split}', { params, body }))
      take(answer, false)
      sent = upTo
      problem = ''
    } catch (e) {
      problem = e instanceof ApiError ? errorText(e) : t('error.unknown')
      if (e instanceof ApiError && e.code === 'split_changed') await again()
    } finally {
      saving = false
    }
    return !problem && sent === changes
  }
  /** Somebody else was faster. */
  async function again() {
    toasts.show(errorText(new ApiError('split_changed', '', 409)), true)
    await attempt(async () =>
      take(await ok(api.GET('/api/v1/splits/{split}', { params: { path: { split: id } } }))),
    )
  }
  onDestroy(() => {
    if (changes !== sent) save()
  })
  function edit(next: Part[]) {
    if (next === parts) return
    parts = next
    touched = true
    changed()
  }
  const rename = (i: number, change: Partial<Part>) =>
    edit(parts.map((p, k) => (k === i ? { ...p, ...change } : p)))
  function all() {
    const selected = chosen < parts.length
    edit(parts.map((p) => ({ ...p, selected })))
  }

  /** Runs something that answers with the new state. */
  async function act(work: () => Promise<S['SplitView']>) {
    if (busy) return
    busy = true
    try {
      take(await work())
    } catch (e) {
      if (e instanceof ApiError && e.code === 'split_changed') await again()
      else await attempt(() => Promise.reject(e))
    } finally {
      busy = false
    }
  }
  async function look(method: S['SplitMethod']) {
    if (touched && !(await ask(t('split.look_ask'), t('split.look')))) return
    if (changes !== sent && !problem) await save()
    await act(async () => {
      const body = { version: split!.version, method }
      const answer = await ok(api.POST('/api/v1/splits/{split}/detect', { params, body }))
      touched = false
      return answer
    })
  }
  async function apply() {
    if (!chosen || busy) return
    const question = t('split.replace_ask', { n: chosen })
    if (options?.replace && !(await ask(question, t('split.apply', { n: chosen })))) return
    if (!(await save())) return
    audio.pause()
    const body = () => ({ version: split!.version })
    await act(() => ok(api.POST('/api/v1/splits/{split}/apply', { params, body: body() })))
  }
  const retry = () => act(() => ok(api.POST('/api/v1/splits/{split}/retry', { params })))
  async function discard() {
    if (
      !(await ask(
        t(split?.track ? 'split.discard_ask' : 'split.discard_file_ask'),
        t('split.discard'),
      ))
    )
      return
    changes = sent
    if (await attempt(() => ok(api.DELETE('/api/v1/splits/{split}', { params }))))
      route.go('/splits')
  }

  // ----- Listening
  const audio = new Audio()
  let position = $state(0)
  let playing = $state(false)
  audio.ontimeupdate = () => (position = audio.currentTime)
  audio.onplay = () => (playing = true)
  audio.onpause = () => (playing = false)
  onDestroy(() => {
    audio.pause()
    audio.removeAttribute('src')
  })
  function play(from: number) {
    monitor.stop()
    if (!audio.src) audio.src = `/api/v1/splits/${id}/audio`
    audio.currentTime = Math.max(0, from)
    audio.play().catch(() => {})
  }

  function retime(input: HTMLInputElement, i: number) {
    const at = readTime(input.value)
    if (at != null) edit(move(parts, i, at, duration))
    input.value = writeTime(parts[i]!.start)
  }
</script>

{#if gone}
  <h1>{t('not_found')}</h1>
  <a class="text-accent underline" href="/splits">{t('splits')}</a>
{:else if split && options}
  <header class="flex flex-wrap items-start gap-3">
    <div class="min-w-0 grow basis-64">
      <a class="hint underline" href="/splits">{t('splits')}</a>
      <h1 class="break-words">{split.title}</h1>
      <p class="hint">
        {split.artist || '–'} · {clock(split.duration)} · {split.created_by}
        {#if split.expires_at}
          · {t('split.expires', { date: dateTime(split.expires_at) })}
        {/if}
      </p>
    </div>
    <SplitState {split} />
    {#if split.state === 'failed'}
      <button class="btn" aria-disabled={busy} onclick={retry}>
        <RotateCw size={18} />{t('downloads.retry')}
      </button>
    {/if}
    {#if !split.finished_at}
      <button class="btn" onclick={discard}><Trash2 size={18} />{t('split.discard')}</button>
    {/if}
  </header>

  {#if split.error && split.state !== 'done'}
    <div class="rounded-lg bg-warn-soft px-4 py-2 text-sm" role="status">
      <p>{t(`split.error.${split.error}`)}</p>
      {#if split.message && split.state === 'failed'}
        <details>
          <summary class="hint">{t('module.details')}</summary>
          <p class="hint break-words" lang="en">{split.message}</p>
        </details>
      {/if}
    </div>
  {/if}
  {#if working}
    <div class="panel grid gap-2 p-4" role="status">
      <p>{t(`split.working.${working}`)}</p>
      <span class="block h-1.5 overflow-hidden rounded-full bg-line" aria-hidden="true">
        <span class="block h-full bg-accent" style:width="{(split.progress ?? 0) * 100}%"></span>
      </span>
    </div>
  {/if}
  {#if split.state === 'done'}
    <p class="panel flex flex-wrap items-center gap-3 p-4">
      <CheckIcon size={18} class="text-good" />
      <span class="grow">{t('split.done')}</span>
      <a class="btn" href="/library?folder={encodeURIComponent(options.folder)}">
        <Folder size={18} />{t('split.open_folder')}
      </a>
    </p>
  {/if}

  {#if editable && duration}
    <section class="panel grid gap-5 p-4">
      <Timeline
        split={id}
        {duration}
        {position}
        disabled={!editable}
        bind:parts={() => parts, edit}
        onplay={play}
        onjoin={(i) => edit(join(parts, i))}
      />
      <details open={parts.length < 2}>
        <summary class="font-medium">{t('split.other_way')}</summary>
        <div class="pt-3">
          {#key split.method}
            <Method
              method={split.method}
              chapters={split.chapters}
              description={split.description}
              {busy}
              onlook={look}
            />
          {/key}
        </div>
      </details>
    </section>
  {/if}

  {#if parts.length}
    <section class="panel" aria-label={t('split.parts')}>
      <div class="flex flex-wrap items-center gap-2 px-4 py-3">
        <h2 class="grow">{t('split.parts')} <span class="num tag">{parts.length}</span></h2>
        {#if playing}
          <button class="btn" onclick={() => audio.pause()}>
            <Pause size={18} />{t('pause')}
          </button>
        {/if}
        {#if editable}
          <button class="btn" onclick={() => edit(swap(parts))}>
            <ArrowLeftRight size={18} />{t('split.swap')}
          </button>
          <button class="btn" onclick={all}>
            {t(chosen < parts.length ? 'downloads.all' : 'split.none')}
          </button>
        {/if}
      </div>
      <ol>
        {#each parts as part, i (i)}
          {const seen = $derived(split.parts[i])}
          {const called = $derived(part.title || t('split.part', { n: i + 1 }))}
          <li
            class="grid grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-3 gap-y-2 border-t border-line px-4 py-2 lg:grid-cols-[auto_7rem_minmax(0,1fr)_minmax(0,1fr)_auto_auto] {part.selected
              ? ''
              : 'text-soft'}"
          >
            <input
              type="checkbox"
              aria-label="{t('split.keep')}: {called}"
              checked={part.selected}
              disabled={!editable}
              onchange={() => rename(i, { selected: !part.selected })}
            />
            <input
              class="input num max-lg:max-w-32"
              aria-label="{t('split.start')}: {called}"
              value={writeTime(part.start)}
              disabled={!editable || !i}
              onchange={(e) => retime(e.currentTarget, i)}
            />
            <span class="num hint text-right lg:order-1">
              {clock(end(parts, i, duration) - part.start)}
            </span>
            <input
              class="input max-lg:col-span-3"
              aria-label="{t('track.artist')}, {i + 1}"
              placeholder={t('track.artist')}
              value={part.artist}
              disabled={!editable}
              maxlength="500"
              oninput={(e) => rename(i, { artist: e.currentTarget.value })}
            />
            <input
              class="input max-lg:col-span-3"
              aria-label="{t('track.title')}, {i + 1}"
              placeholder={t('track.title')}
              value={part.title}
              disabled={!editable}
              aria-invalid={part.selected && !part.title.trim()}
              maxlength="500"
              oninput={(e) => rename(i, { title: e.currentTarget.value })}
            />
            <span class="flex justify-end max-lg:col-span-3">
              {#if editable}
                <button
                  class="icon-btn"
                  aria-label="{t(i ? 'split.listen_cut' : 'split.listen')}: {called}"
                  title={t(i ? 'split.listen_cut' : 'split.listen')}
                  onclick={() => play(part.start - (i ? 5 : 0))}
                >
                  <Play size={16} />
                </button>
                <button
                  class="icon-btn"
                  disabled={!splittable(parts, i, duration)}
                  aria-label="{t('split.divide')}: {called}"
                  title={t('split.divide')}
                  onclick={() => edit(divide(parts, i, position, duration))}
                >
                  <SquareSplitVertical size={16} />
                </button>
                <button
                  class="icon-btn"
                  disabled={i + 1 === parts.length}
                  aria-label="{t('split.join')}: {called}"
                  title={t('split.join')}
                  onclick={() => edit(join(parts, i))}
                >
                  <Unlink2 size={16} />
                </button>
              {/if}
            </span>
            {#if part.track != null || part.known != null || (part.selected && seen?.file)}
              <span class="hint order-2 col-span-full flex flex-wrap items-center gap-2">
                {#if part.track != null}
                  <span class="tag text-good!">{t('split.saved')}</span>
                {:else if part.known != null}
                  <span class="tag">{t('downloads.in_library')}</span>
                {/if}
                {#if part.selected && seen?.file}<span class="break-all">{seen.file}</span>{/if}
              </span>
            {/if}
          </li>
        {/each}
      </ol>
    </section>
  {/if}

  {#if editable}
    <section class="panel grid gap-4 p-4" oninput={changed} onchange={changed}>
      <h2>{t('split.common')}</h2>
      <div class="grid gap-4 sm:grid-cols-3">
        <Field label={t('track.album')}>
          <input class="input" bind:value={options.album} maxlength="500" />
        </Field>
        <Field label={t('track.genre')}>
          <input class="input" bind:value={options.genre} maxlength="500" />
        </Field>
        <Field label={t('track.year')}>
          <input
            class="input num"
            type="number"
            min="0"
            max="9999"
            bind:value={
              () => options!.year, (year) => (options!.year = Number.isInteger(year) ? year : null)
            }
          />
        </Field>
      </div>
      {#if split.track != null}
        <Check
          label={t('split.replace')}
          hint={t('split.replace.help')}
          bind:checked={options.replace}
        />
      {/if}
      <Options bind:options list={false} placed={!options.replace} onpiece={changed} />
      <Field label={t('names.first')} class="max-w-40">
        <input
          class="input num"
          type="number"
          min="0"
          max="99999"
          required
          bind:value={
            () => options!.first, (first) => (options!.first = Math.max(0, Math.floor(first || 0)))
          }
        />
      </Field>
      <div class="flex flex-wrap items-center gap-3">
        <button class="btn btn-primary" aria-disabled={!chosen || busy} onclick={apply}>
          <Scissors size={18} />{t('split.apply', { n: chosen })}
        </button>
        <p class="text-sm {problem ? 'text-bad' : 'text-soft'}" role="status">
          {problem || t(changes === sent ? 'split.kept' : 'split.keeping')}
        </p>
      </div>
    </section>
  {/if}
{/if}

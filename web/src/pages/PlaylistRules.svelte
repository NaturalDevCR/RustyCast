<script lang="ts">
  import { ListFilter, X } from '@lucide/svelte'
  import { api, ok, type S } from '../lib/api'
  import { span } from '../lib/format'
  import { lang, t } from '../lib/i18n.svelte'
  import { KEYS, keyName } from '../lib/keys'
  import { live } from '../lib/live.svelte'
  import { loadMoods, suggestGenres } from '../lib/moods'
  import { KINDS, blank, complete, type Kind, type Rule } from '../lib/rules'
  import { attempt } from '../lib/toast.svelte'
  import Values from '../ui/Values.svelte'

  let {
    playlist,
    folders,
    own,
    onsaved,
  }: { playlist: S['Playlist']; folders: S['Folder'][]; own: boolean; onsaved: () => void } =
    $props()

  const params = $derived({ path: { station: playlist.station, playlist: playlist.id } })
  /** What somebody has changed and not saved. */
  let draft = $state.raw<Rule[] | null>(null)
  const rules = $derived(draft ?? playlist.rules)
  const changed = $derived(JSON.stringify(rules) !== JSON.stringify(playlist.rules))
  const ready = $derived(rules.length > 0 && rules.every(complete))
  let found = $state.raw<S['RulePreview'] | null>(null)

  const put = (i: number, rule: Rule) => (draft = rules.with(i, rule))
  const names: Record<Kind, string> = $derived({
    tempo: 'BPM',
    energy: t('track.energy'),
    key: t('track.key'),
    genre: t('track.genre'),
    artist: t('track.artist'),
    year: t('track.year'),
    mood: t('mood'),
    folder: t('rules.folder'),
    added: t('rules.added'),
  })
  const keys = $derived(
    KEYS.map((code) => ({ value: code, label: `${code} · ${keyName(code, lang.code)}` })),
  )
  const places = $derived(
    folders.map((f) => ({ value: f.path, label: f.path || t('library.root') })),
  )
  const suggestArtists = async (search: string) =>
    (
      await ok(api.GET('/api/v1/tracks/values', { params: { query: { field: 'artist', search } } }))
    ).map((v) => v.value)

  let moods = $state.raw<S['LibraryMood'][]>([])
  $effect(() => {
    void live.libraryVersion
    loadMoods().then(
      (all) => (moods = all),
      () => {},
    )
  })

  $effect(() => {
    void live.libraryVersion
    const body = { rules }
    if (!own || !ready) {
      found = null
      return
    }
    let current = true
    // Not for every key that is pressed.
    const timer = setTimeout(async () => {
      const path = '/api/v1/stations/{station}/playlists/{playlist}/rules/preview'
      const answer = await ok(api.POST(path, { params, body })).catch(() => null)
      if (current) found = answer
    }, 300)
    return () => {
      current = false
      clearTimeout(timer)
    }
  })

  const save = (e: SubmitEvent) => {
    e.preventDefault()
    return attempt(async () => {
      const path = '/api/v1/stations/{station}/playlists/{playlist}/rules'
      playlist = await ok(api.PUT(path, { params, body: { rules } }))
      draft = null
      onsaved()
    }, t('saved'))
  }
  const number = (e: Event) => {
    const value = (e.currentTarget as HTMLInputElement).valueAsNumber
    return Number.isFinite(value) ? value : null
  }
</script>

{#snippet limits(
  rule: Extract<Rule, { type: 'tempo' | 'energy' | 'year' }>,
  i: number,
  all: [number, number],
)}
  {#each ['min', 'max'] as const as end (end)}
    <label class="flex items-center gap-2">
      <span class="label">{t(end === 'min' ? 'rules.from' : 'rules.to')}</span>
      <input
        class="input num w-24!"
        type="number"
        min={all[0]}
        max={all[1]}
        step={rule.type === 'year' ? 1 : 'any'}
        disabled={!own}
        value={rule[end] ?? ''}
        oninput={(e) => put(i, { ...rule, [end]: number(e) })}
      />
    </label>
  {/each}
{/snippet}

{#snippet not(rule: Extract<Rule, { values: unknown[] }>, i: number)}
  <select
    class="input w-auto!"
    aria-label={t('rules.condition')}
    disabled={!own}
    value={rule.not ? 'not' : 'is'}
    onchange={(e) => put(i, { ...rule, not: e.currentTarget.value === 'not' })}
  >
    <option value="is">{t(rule.type === 'folder' ? 'rules.inside' : 'rules.is')}</option>
    <option value="not">{t(rule.type === 'folder' ? 'rules.outside' : 'rules.is_not')}</option>
  </select>
{/snippet}

<form class="panel grid gap-3 p-4" aria-label={t('rules')} onsubmit={save}>
  <h2>{t('rules')}</h2>
  <p class="hint">{t('rules.hint')}</p>
  {#if rules.length}
    <ul class="grid gap-2">
      {#each rules as rule, i (i)}
        <li
          class="flex items-start gap-2 rounded-lg border border-line p-2 pl-3"
          aria-label={names[rule.type]}
        >
          <div class="flex min-w-0 grow flex-wrap items-center gap-x-4 gap-y-2">
            <span class="min-w-24 font-medium">{names[rule.type]}</span>
            {#if rule.type === 'tempo'}
              {@render limits(rule, i, [20, 300])}
            {:else if rule.type === 'energy'}
              {@render limits(rule, i, [1, 10])}
              <span class="hint">{t('rhythm.energy_hint')}</span>
            {:else if rule.type === 'year'}
              {@render limits(rule, i, [0, 9999])}
            {:else if rule.type === 'key'}
              <Values
                values={rule.keys}
                label={names.key}
                options={keys}
                readonly={!own}
                onchange={(keys) => put(i, { ...rule, keys })}
              />
              <label class="flex min-h-9 items-center gap-2">
                <input
                  type="checkbox"
                  disabled={!own}
                  checked={!!rule.compatible}
                  onchange={(e) => put(i, { ...rule, compatible: e.currentTarget.checked })}
                />
                {t('library.compatible')}
              </label>
            {:else if rule.type === 'added'}
              <select
                class="input w-auto!"
                aria-label={t('rules.condition')}
                disabled={!own}
                value={rule.days != null ? 'days' : 'dates'}
                onchange={(e) =>
                  put(
                    i,
                    e.currentTarget.value === 'days'
                      ? { type: 'added', days: 30 }
                      : { type: 'added', from: null, to: null },
                  )}
              >
                <option value="days">{t('rules.last_days')}</option>
                <option value="dates">{t('rules.dates')}</option>
              </select>
              {#if rule.days != null}
                <input
                  class="input num w-24!"
                  type="number"
                  min="1"
                  max="36500"
                  required
                  aria-label={t('rules.days')}
                  disabled={!own}
                  value={rule.days}
                  onchange={(e) => put(i, { ...rule, days: number(e) ?? 30 })}
                />
                <span class="label">{t('rules.days')}</span>
              {:else}
                {#each ['from', 'to'] as const as end (end)}
                  <label class="flex items-center gap-2">
                    <span class="label">{t(end === 'from' ? 'rules.from' : 'rules.to')}</span>
                    <input
                      class="input w-40!"
                      type="date"
                      disabled={!own}
                      value={rule[end] ?? ''}
                      onchange={(e) => put(i, { ...rule, [end]: e.currentTarget.value || null })}
                    />
                  </label>
                {/each}
              {/if}
            {:else if rule.type === 'mood'}
              {@render not(rule, i)}
              <Values
                values={rule.values.map(String)}
                label={names.mood}
                options={moods.map((m) => ({ value: String(m.id), label: m.name }))}
                readonly={!own}
                onchange={(values) => put(i, { ...rule, values: values.map(Number) })}
              />
              {#if own && !moods.length}<span class="hint">{t('rules.no_moods')}</span>{/if}
            {:else}
              {@render not(rule, i)}
              <Values
                values={rule.values}
                label={names[rule.type]}
                options={rule.type === 'folder' ? places : undefined}
                suggest={rule.type === 'folder'
                  ? undefined
                  : rule.type === 'genre'
                    ? suggestGenres
                    : suggestArtists}
                readonly={!own}
                onchange={(values) => put(i, { ...rule, values })}
              />
            {/if}
          </div>
          {#if own}
            <button
              type="button"
              class="icon-btn"
              aria-label="{t('rules.remove')}: {names[rule.type]}"
              onclick={() => (draft = rules.toSpliced(i, 1))}
            >
              <X size={18} />
            </button>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
  {#if own}
    <div class="flex flex-wrap items-center gap-x-4 gap-y-2">
      <label class="btn relative">
        <ListFilter size={18} />{t('rules.add')}
        <select
          class="absolute inset-0 cursor-pointer opacity-0"
          aria-label={t('rules.add')}
          value="-"
          onchange={(e) => {
            draft = [...rules, blank(e.currentTarget.value as Kind)]
            e.currentTarget.value = '-'
          }}
        >
          <option value="-" disabled>{t('rules.add')}</option>
          {#each KINDS as kind (kind)}<option value={kind}>{names[kind]}</option>{/each}
        </select>
      </label>
      <div class="hint min-w-0 grow" role="status">
        {#if rules.length && !ready}
          {t('rules.incomplete')}
        {:else if found}
          <p class={found.total ? 'font-medium text-ink' : 'font-medium text-bad'}>
            {found.total
              ? `${t('rules.matches')}: ${t('tracks.n', { n: found.total })} · ${span(found.seconds)}`
              : t('rules.none')}
          </p>
          {#if found.first.length}
            <p class="truncate">
              {found.first.map((x) => x.title).join(', ')}{found.total > found.first.length
                ? '…'
                : ''}
            </p>
          {/if}
          {#if found.waiting && rules.some( (r) => ['tempo', 'energy', 'key', 'mood'].includes(r.type) )}
            <p>{t('rules.waiting', { n: found.waiting })}</p>
          {/if}
        {/if}
      </div>
      {#if changed}
        <div class="ml-auto flex gap-2">
          <button type="button" class="btn" onclick={() => (draft = null)}>{t('discard')}</button>
          <button class="btn btn-primary">{t('save')}</button>
        </div>
      {/if}
    </div>
  {/if}
</form>

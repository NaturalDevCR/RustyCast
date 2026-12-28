<script lang="ts">
  import { Pencil, Plus } from '@lucide/svelte'
  import { api, ok, type S } from '../lib/api'
  import { span } from '../lib/format'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { EXAMPLES, NO_LIMITS, automatic, loadMoods, suggestGenres } from '../lib/moods'
  import { attempt } from '../lib/toast.svelte'
  import { ask } from '../ui/ask.svelte'
  import Dialog from '../ui/Dialog.svelte'
  import Empty from '../ui/Empty.svelte'
  import Field from '../ui/Field.svelte'
  import Values from '../ui/Values.svelte'

  let { onclose }: { onclose: () => void } = $props()

  let moods = $state.raw<S['LibraryMood'][] | null>(null)
  /** The mood that is being changed. A new one has no number. */
  let draft = $state<{ id: number | null; name: string; limits: S['MoodLimits'] } | null>(null)
  let found = $state.raw<S['RulePreview'] | null>(null)

  const load = () => attempt(async () => (moods = await loadMoods(true)))
  $effect(() => {
    void live.libraryVersion
    load()
  })
  $effect(() => {
    void live.libraryVersion
    const body = draft && $state.snapshot(draft.limits)
    if (!body || !automatic(body)) {
      found = null
      return
    }
    let current = true
    // Not for every key that is pressed.
    const timer = setTimeout(async () => {
      const answer = await ok(api.POST('/api/v1/moods/preview', { body })).catch(() => null)
      if (current) found = answer
    }, 300)
    return () => {
      current = false
      clearTimeout(timer)
    }
  })

  const range = (min?: number | null, max?: number | null) =>
    min != null && max != null
      ? `${min}–${max}`
      : min != null
        ? `${t('rules.from')} ${min}`
        : `${t('rules.to')} ${max}`
  const summary = ({ limits: l, tracks }: S['LibraryMood']) =>
    [
      t('tracks.n', { n: tracks ?? 0 }),
      ...(l.energy_min != null || l.energy_max != null
        ? [`${t('track.energy')} ${range(l.energy_min, l.energy_max)}`]
        : []),
      ...(l.tempo_min != null || l.tempo_max != null
        ? [`BPM ${range(l.tempo_min, l.tempo_max)}`]
        : []),
      ...(automatic(l) ? [] : [t('moods.by_hand')]),
    ].join(' · ')

  const examples = () =>
    attempt(async () => {
      for (const { name, limits } of EXAMPLES) {
        const body = { name: t(name), limits: { ...NO_LIMITS, ...limits } }
        await ok(api.POST('/api/v1/moods', { body }))
      }
      await load()
    })
  const save = (e: SubmitEvent) => {
    e.preventDefault()
    const { id, ...body } = $state.snapshot(draft!)
    return attempt(async () => {
      if (id == null) await ok(api.POST('/api/v1/moods', { body }))
      else await ok(api.PUT('/api/v1/moods/{mood}', { params: { path: { mood: id } }, body }))
      draft = null
      await load()
    })
  }
  async function remove() {
    const { id, name } = draft!
    if (!(await ask(t('moods.delete_ask', { name }), t('delete')))) return
    await attempt(async () => {
      await ok(api.DELETE('/api/v1/moods/{mood}', { params: { path: { mood: id! } } }))
      draft = null
      await load()
    })
  }
  const number = (e: Event) => {
    const value = (e.currentTarget as HTMLInputElement).valueAsNumber
    return Number.isFinite(value) ? value : null
  }
</script>

{#snippet limits(what: 'energy' | 'tempo', name: string, min: number, max: number)}
  <fieldset class="grid gap-1">
    <legend class="label mb-1">{name}</legend>
    <div class="flex flex-wrap items-center gap-x-4 gap-y-2">
      {#each ['min', 'max'] as const as end (end)}
        <label class="flex items-center gap-2">
          <span class="label">{t(end === 'min' ? 'rules.from' : 'rules.to')}</span>
          <input
            class="input num w-24!"
            type="number"
            {min}
            {max}
            step="any"
            value={draft!.limits[`${what}_${end}`] ?? ''}
            oninput={(e) => (draft!.limits[`${what}_${end}`] = number(e))}
          />
        </label>
      {/each}
    </div>
  </fieldset>
{/snippet}

<Dialog title={t('moods')} {onclose}>
  {#if draft}
    <form id="mood" class="grid gap-4" onsubmit={save}>
      <Field label={t('name')}>
        <input
          class="input"
          bind:value={draft.name}
          required
          maxlength="40"
          pattern="[^,]*\S[^,]*"
          title={t('moods.name_hint')}
        />
      </Field>
      {@render limits('energy', t('track.energy'), 1, 10)}
      {@render limits('tempo', 'BPM', 20, 300)}
      <div class="hint" role="status">
        {#if !automatic(draft.limits)}
          {t('moods.by_hand_hint')}
        {:else if found}
          <p class="font-medium text-ink">
            {t('moods.matches')}: {t('tracks.n', { n: found.total })} · {span(found.seconds)}
          </p>
          {#if found.first.length}
            <p class="truncate">
              {found.first.map((x) => x.title).join(', ')}{found.total > found.first.length
                ? '…'
                : ''}
            </p>
          {/if}
          {#if found.waiting}<p>{t('rules.waiting', { n: found.waiting })}</p>{/if}
        {/if}
      </div>
      {#each ['genres', 'not_genres'] as const as list (list)}
        <div class="grid gap-1">
          <span class="label">{t(`moods.${list}`)}</span>
          <Values
            values={draft.limits[list] ?? []}
            label={t(`moods.${list}`)}
            suggest={suggestGenres}
            onchange={(values) => (draft!.limits[list] = values)}
          />
          <span class="hint">{t(`moods.${list}_hint`)}</span>
        </div>
      {/each}
    </form>
  {:else}
    <p class="hint">{t('moods.hint')}</p>
    {#if moods?.length}
      <ul class="grid gap-2">
        {#each moods as mood (mood.id)}
          <li class="flex items-center gap-2 rounded-lg border border-line py-1.5 pr-1.5 pl-3">
            <div class="min-w-0 grow">
              <strong class="block truncate font-medium">{mood.name}</strong>
              <span class="hint">{summary(mood)}</span>
            </div>
            <button
              class="icon-btn"
              aria-label="{t('moods.edit')}: {mood.name}"
              onclick={() =>
                (draft = {
                  id: mood.id,
                  name: mood.name,
                  limits: structuredClone({ ...NO_LIMITS, ...mood.limits }),
                })}
            >
              <Pencil size={16} />
            </button>
          </li>
        {/each}
      </ul>
    {:else if moods}
      <Empty text={t('moods.empty')} />
    {/if}
  {/if}
  {#snippet footer()}
    {#if draft}
      {#if draft.id != null}
        <button class="btn btn-bad mr-auto" onclick={remove}>{t('delete')}</button>
      {/if}
      <button class="btn" onclick={() => (draft = null)}>{t('cancel')}</button>
      <button class="btn btn-primary" form="mood">{t('save')}</button>
    {:else}
      {#if moods && !moods.length}
        <button class="btn" onclick={examples}>{t('moods.examples')}</button>
      {/if}
      <button
        class="btn btn-primary"
        onclick={() => (draft = { id: null, name: '', limits: structuredClone(NO_LIMITS) })}
      >
        <Plus size={18} />{t('moods.new')}
      </button>
    {/if}
  {/snippet}
</Dialog>

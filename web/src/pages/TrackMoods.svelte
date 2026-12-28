<script lang="ts">
  import { Hand } from '@lucide/svelte'
  import { api, ok, type S } from '../lib/api'
  import { t } from '../lib/i18n.svelte'
  import { correct, loadMoods } from '../lib/moods'
  import { attempt } from '../lib/toast.svelte'

  let {
    track,
    manager,
    onsaved,
  }: { track: S['Track']; manager: boolean; onsaved: (track: S['Track']) => void } = $props()

  let moods = $state.raw<S['LibraryMood'][]>([])
  attempt(async () => (moods = await loadMoods()))
  const manual = $derived(track.moods.filter((m) => m.manual))

  const set = (ids: number[], has: boolean | null) =>
    attempt(async () => {
      for (const id of ids) await correct(id, [track.id], has)
      const params = { path: { track: track.id } }
      onsaved(await ok(api.GET('/api/v1/tracks/{track}', { params })))
    })
</script>

{#if moods.length}
  <section class="grid gap-3 border-t border-line pt-4" aria-label={t('moods')}>
    <h3>{t('moods')}</h3>
    <div class="flex flex-wrap items-center gap-2">
      {#each moods as mood (mood.id)}
        {const its = $derived(track.moods.find((m) => m.id === mood.id))}
        <button
          type="button"
          class="btn {its?.has ? 'border-accent bg-accent-soft' : 'text-soft'}"
          aria-pressed={!!its?.has}
          disabled={!manager}
          title={its?.manual ? t('rhythm.from.manual') : undefined}
          onclick={() => set([mood.id], !its?.has)}
        >
          {mood.name}
          {#if its?.manual}
            <Hand size={14} /><span class="sr-only">({t('rhythm.from.manual')})</span>
          {/if}
        </button>
      {/each}
      {#if manager && manual.length}
        <button
          type="button"
          class="btn btn-quiet ml-auto"
          onclick={() =>
            set(
              manual.map((m) => m.id),
              null,
            )}
        >
          {t('rhythm.reset')}
        </button>
      {/if}
    </div>
    {#if manager}<p class="hint">{t('moods.correct_hint')}</p>{/if}
  </section>
{/if}

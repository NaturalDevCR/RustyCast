<script lang="ts">
  import type { S } from '../lib/api'
  import { t } from '../lib/i18n.svelte'
  import { correct, loadMoods } from '../lib/moods'
  import { attempt } from '../lib/toast.svelte'
  import Dialog from '../ui/Dialog.svelte'
  import Empty from '../ui/Empty.svelte'

  let { tracks, onclose, ondone }: { tracks: number[]; onclose: () => void; ondone: () => void } =
    $props()

  const CHOICES = { add: true, remove: false, automatic: null }
  let moods = $state.raw<S['LibraryMood'][] | null>(null)
  attempt(async () => (moods = await loadMoods()))
  let chosen = $state<Record<number, keyof typeof CHOICES | ''>>({})

  async function save(e: SubmitEvent) {
    e.preventDefault()
    await attempt(async () => {
      for (const [mood, choice] of Object.entries(chosen))
        if (choice) await correct(Number(mood), tracks, CHOICES[choice])
      ondone()
      onclose()
    }, t('saved'))
  }
</script>

<Dialog title={t('moods.correct')} {onclose}>
  {#if moods?.length}
    <form class="grid gap-3" onsubmit={save}>
      <p class="hint">{t('moods.bulk_hint', { n: tracks.length })}</p>
      {#each moods as mood (mood.id)}
        <label class="flex items-center justify-between gap-3">
          <span class="min-w-0 truncate">{mood.name}</span>
          <select
            class="input w-44! shrink-0"
            value={chosen[mood.id] ?? ''}
            onchange={(e) => (chosen[mood.id] = e.currentTarget.value as keyof typeof CHOICES)}
          >
            <option value="">{t('moods.keep')}</option>
            <option value="add">{t('add')}</option>
            <option value="remove">{t('remove')}</option>
            <option value="automatic">{t('rhythm.reset')}</option>
          </select>
        </label>
      {/each}
      <button
        class="btn btn-primary justify-self-end"
        disabled={!Object.values(chosen).some(Boolean)}
      >
        {t('save')}
      </button>
    </form>
  {:else if moods}
    <Empty text={t('moods.empty')} />
  {/if}
</Dialog>

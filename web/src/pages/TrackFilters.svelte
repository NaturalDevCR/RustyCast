<script module lang="ts">
  export type Filters = {
    bpm_min?: number
    bpm_max?: number
    key?: string
    compatible?: boolean
    mood?: number
  }

  /**
   * The filters as the server is asked. The list shows tempos as whole numbers, so a whole limit
   * covers all that is shown as that number. Tempos have at most two decimals.
   */
  export const asQuery = (f: Filters): Filters => ({
    ...f,
    bpm_min: f.bpm_min != null && Number.isInteger(f.bpm_min) ? f.bpm_min - 0.5 : f.bpm_min,
    bpm_max:
      f.bpm_max != null && Number.isInteger(f.bpm_max) ? (f.bpm_max * 100 + 49) / 100 : f.bpm_max,
  })
</script>

<script lang="ts">
  import type { S } from '../lib/api'
  import { lang, t } from '../lib/i18n.svelte'
  import { KEYS, keyName } from '../lib/keys'
  import { live } from '../lib/live.svelte'
  import { loadMoods } from '../lib/moods'
  import Field from '../ui/Field.svelte'

  let { filters = $bindable() }: { filters: Filters } = $props()

  let moods = $state.raw<S['LibraryMood'][]>([])
  $effect(() => {
    void live.libraryVersion
    loadMoods().then(
      (all) => (moods = all),
      () => {},
    )
  })

  // An empty number field is null, which the address must not contain.
  const number = (e: Event) => {
    const value = (e.currentTarget as HTMLInputElement).valueAsNumber
    return Number.isFinite(value) ? value : undefined
  }
</script>

<div class="flex flex-wrap items-end gap-3 border-b border-line p-3">
  <Field label={t('library.bpm_min')} class="w-24">
    <input
      class="input num"
      type="number"
      min="20"
      max="300"
      value={filters.bpm_min ?? ''}
      onchange={(e) => (filters = { ...filters, bpm_min: number(e) })}
    />
  </Field>
  <Field label={t('library.bpm_max')} class="w-24">
    <input
      class="input num"
      type="number"
      min="20"
      max="300"
      value={filters.bpm_max ?? ''}
      onchange={(e) => (filters = { ...filters, bpm_max: number(e) })}
    />
  </Field>
  <Field label={t('track.key')} class="w-44">
    <select
      class="input"
      value={filters.key ?? ''}
      onchange={(e) => {
        const key = e.currentTarget.value || undefined
        // Without a key there is nothing to be compatible with.
        filters = { ...filters, key, compatible: key ? filters.compatible : undefined }
      }}
    >
      <option value="">{t('library.key_any')}</option>
      {#each KEYS as code (code)}<option value={code}>
          {code} · {keyName(code, lang.code)}
        </option>{/each}
    </select>
  </Field>
  <label class="flex min-h-9 items-center gap-2">
    <input
      type="checkbox"
      disabled={!filters.key}
      checked={!!filters.compatible}
      onchange={(e) => (filters = { ...filters, compatible: e.currentTarget.checked })}
    />
    {t('library.compatible')}
  </label>
  {#if moods.length}
    <Field label={t('mood')} class="w-44">
      <select
        class="input"
        value={filters.mood ?? ''}
        onchange={(e) =>
          (filters = { ...filters, mood: Number(e.currentTarget.value) || undefined })}
      >
        <option value="">{t('library.key_any')}</option>
        {#each moods as mood (mood.id)}<option value={mood.id}>{mood.name}</option>{/each}
      </select>
    </Field>
  {/if}
  <button class="btn" onclick={() => (filters = {})}>{t('library.filters_clear')}</button>
</div>

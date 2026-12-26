<script lang="ts">
  import { Plus, Trash2 } from '@lucide/svelte'
  import type { S } from '../lib/api'
  import { lang, t } from '../lib/i18n.svelte'

  let {
    windows = $bindable(),
    empty,
    single = false,
  }: {
    windows: S['Window'][]
    empty: string
    /** Exactly one period. */
    single?: boolean
  } = $props()

  // 1 January 2024 was a Monday.
  const dayName = (d: number, style: 'narrow' | 'long') =>
    new Date(2024, 0, d).toLocaleDateString(lang.code, { weekday: style })

  function toggle(w: S['Window'], day: number) {
    const all = [1, 2, 3, 4, 5, 6, 7]
    const days = w.days?.length ? w.days : all
    const next = days.includes(day) ? days.filter((d) => d !== day) : [...days, day].sort()
    w.days = next.length === 7 || next.length === 0 ? [] : next
  }
</script>

<div class="grid gap-3">
  {#each windows as w, i (i)}
    <div class="grid gap-3 rounded-md border border-line bg-raised p-3">
      <div class="flex flex-wrap items-center gap-2">
        <input
          type="time"
          class="input num w-32!"
          bind:value={w.from}
          required
          aria-label={t('window.from')}
        />
        <span aria-hidden="true">–</span>
        <input
          type="time"
          class="input num w-32!"
          bind:value={w.to}
          required
          aria-label={t('window.to')}
        />
        {#if !single}
          <button
            type="button"
            class="icon-btn ml-auto"
            aria-label={t('remove')}
            onclick={() => windows.splice(i, 1)}
          >
            <Trash2 size={18} />
          </button>
        {/if}
      </div>
      <div class="flex flex-wrap gap-1" role="group" aria-label={t('window.days')}>
        {#each [1, 2, 3, 4, 5, 6, 7] as d (d)}
          {const on = $derived(!w.days?.length || w.days.includes(d))}
          <button
            type="button"
            aria-pressed={on}
            aria-label={dayName(d, 'long')}
            title={dayName(d, 'long')}
            onclick={() => toggle(w, d)}
            class="size-10 rounded-md border font-medium uppercase {on
              ? 'border-accent bg-accent text-on-accent'
              : 'border-line text-soft'}"
          >
            {dayName(d, 'narrow')}
          </button>
        {/each}
      </div>
      <details open={!!(w.first_date || w.last_date)}>
        <summary class="hint">{t('window.season')}</summary>
        <div class="mt-2 grid grid-cols-2 gap-2">
          <label class="grid gap-1">
            <span class="label">{t('window.first')}</span>
            <input
              type="date"
              class="input"
              value={w.first_date ?? ''}
              onchange={(e) => (w.first_date = e.currentTarget.value || null)}
            />
          </label>
          <label class="grid gap-1">
            <span class="label">{t('window.last')}</span>
            <input
              type="date"
              class="input"
              value={w.last_date ?? ''}
              onchange={(e) => (w.last_date = e.currentTarget.value || null)}
            />
          </label>
        </div>
      </details>
    </div>
  {:else}
    <p class="hint">{empty}</p>
  {/each}
  {#if !single}
    <button
      type="button"
      class="btn justify-self-start"
      onclick={() => windows.push({ from: '08:00', to: '12:00', days: [] })}
    >
      <Plus size={18} />{t('window.add')}
    </button>
  {/if}
</div>

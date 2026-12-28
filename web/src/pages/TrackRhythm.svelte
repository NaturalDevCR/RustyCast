<script lang="ts">
  import { untrack } from 'svelte'
  import { api, ok, type S } from '../lib/api'
  import { lang, t } from '../lib/i18n.svelte'
  import { KEYS, keyName } from '../lib/keys'
  import { attempt } from '../lib/toast.svelte'
  import Field from '../ui/Field.svelte'

  let {
    track,
    manager,
    onsaved,
  }: { track: S['Track']; manager: boolean; onsaved: (track: S['Track']) => void } = $props()

  const valuesOf = (x: S['Track']) => ({
    bpm: x.tempo.value ?? null,
    key: x.key.value ?? '',
    energy: x.energy.value ?? null,
  })
  const first = untrack(() => valuesOf(track))
  // What the fields were filled with. Only what differs from it was touched.
  let shown = $state.raw(first)
  let bpm = $state<number | null>(first.bpm)
  let key = $state(first.key)
  let energy = $state<number | null>(first.energy)

  // Other parts of the dialog bring newer values. Fields that nobody touched follow them.
  $effect.pre(() => {
    const next = valuesOf(track)
    untrack(() => {
      if (bpm === shown.bpm) bpm = next.bpm
      if (key === shown.key) key = next.key
      if (energy === shown.energy) energy = next.energy
      shown = next
    })
  })

  const origin = (v: S['Tempo'] | S['TrackKey']) =>
    t(`rhythm.from.${v.source ?? 'none'}`) + (v.doubtful ? ` (${t('track.doubtful')})` : '')
  const energyOrigin = $derived.by(() => {
    const { manual, value, start, end } = track.energy
    if (value == null) return t('rhythm.energy_hint')
    const from = t(`rhythm.from.${manual == null ? 'analysis' : 'manual'}`)
    if (start == null || end == null) return from
    return `${from}, ${t('rhythm.edges', { start, end })}`
  })
  const scaled = (by: number) => {
    const value = Math.round((bpm ?? 0) * by * 100) / 100
    return value >= 20 && value <= 300 ? value : null
  }

  const save = (body: S['RhythmEdit']) =>
    attempt(async () => {
      const params = { path: { track: track.id } }
      const saved = await ok(api.PUT('/api/v1/tracks/{track}/rhythm', { params, body }))
      bpm = saved.tempo.value ?? null
      key = saved.key.value ?? ''
      energy = saved.energy.value ?? null
      onsaved(saved)
    }, t('saved'))

  function submit(e: SubmitEvent) {
    e.preventDefault()
    // What nobody touched stays automatic.
    save({
      bpm: bpm === shown.bpm ? track.tempo.manual : bpm,
      key: key === shown.key ? track.key.manual : key || null,
      energy: energy === shown.energy ? track.energy.manual : energy,
    })
  }
</script>

<form class="grid gap-3 border-t border-line pt-4" aria-label={t('rhythm.title')} onsubmit={submit}>
  <h3>{t('rhythm.title')}</h3>
  <div class="grid gap-4 sm:grid-cols-2">
    <div class="flex items-start gap-2">
      <Field label={t('track.bpm')} hint={origin(track.tempo)} class="grow">
        <input
          class="input num"
          type="number"
          min="20"
          max="300"
          step="0.01"
          disabled={!manager}
          bind:value={bpm}
        />
      </Field>
      {#if manager}
        {#each [{ by: 0.5, text: '÷2', label: t('rhythm.half') }, { by: 2, text: '×2', label: t('rhythm.double') }] as b (b.by)}
          <button
            type="button"
            class="btn mt-6"
            aria-label={b.label}
            title={b.label}
            disabled={scaled(b.by) == null}
            onclick={() => (bpm = scaled(b.by))}
          >
            {b.text}
          </button>
        {/each}
      {/if}
    </div>
    <Field label={t('track.key')} hint={origin(track.key)}>
      <select class="input" disabled={!manager} bind:value={key}>
        <option value="">{t('rhythm.unknown')}</option>
        {#each KEYS as code (code)}<option value={code}>
            {code} · {keyName(code, lang.code)}
          </option>{/each}
      </select>
    </Field>
    <Field label={t('track.energy')} hint={energyOrigin} class="sm:col-span-2">
      <input
        class="input num sm:max-w-32"
        type="number"
        min="1"
        max="10"
        step="0.1"
        disabled={!manager}
        bind:value={energy}
      />
    </Field>
  </div>
  {#if manager}
    <div class="flex flex-wrap justify-end gap-2">
      <button
        type="button"
        class="btn"
        disabled={track.tempo.manual == null &&
          track.key.manual == null &&
          track.energy.manual == null}
        onclick={() => save({ bpm: null, key: null, energy: null })}
      >
        {t('rhythm.reset')}
      </button>
      <button
        class="btn btn-primary"
        disabled={bpm === shown.bpm && key === shown.key && energy === shown.energy}
      >
        {t('rhythm.save')}
      </button>
    </div>
  {/if}
</form>

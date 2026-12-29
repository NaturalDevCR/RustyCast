<script lang="ts">
  import { Plus, Trash2 } from '@lucide/svelte'
  import { api, ok, type S } from '../lib/api'
  import { full, type Full } from '../lib/full'
  import { t } from '../lib/i18n.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Check from '../ui/Check.svelte'
  import Field from '../ui/Field.svelte'
  import Range from '../ui/Range.svelte'
  import Windows from '../ui/Windows.svelte'

  let { id, dj = $bindable() }: { id: number; dj: Full<S['AutoDj']> } = $props()
  let lists = $state.raw<S['Playlist'][]>([])
  $effect(() => {
    const params = { path: { station: id } }
    attempt(async () => {
      const all = await ok(api.GET('/api/v1/stations/{station}/playlists', { params }))
      lists = all.filter((p) => p.enabled && !p.settings.jingle)
    })
  })
</script>

<section class="panel grid gap-4 p-4 sm:grid-cols-2">
  <h2 class="sm:col-span-2">{t('dj.plan')}</h2>
  <Field label="{t('dj.lookahead')}: {dj.lookahead}" hint={t('dj.lookahead_hint')}>
    <Range min={1} max={10} step={1} bind:value={dj.lookahead} />
  </Field>
  <Field label={t('dj.backup')} hint={t('dj.backup_hint')}>
    <select class="input" bind:value={dj.emergency_playlist}>
      <option value={null}>{t('disabled')}</option>
      {#each lists as p (p.id)}
        <option value={p.id}>{p.name} ({p.tracks})</option>
      {/each}
    </select>
  </Field>
  <Check label={t('dj.align')} hint={t('dj.align_hint')} bind:checked={dj.align_hour} />
  <Check label={t('dj.bass')} hint={t('dj.bass_hint')} bind:checked={dj.bass_swap} />
  <Check label={t('dj.votes')} hint={t('dj.votes_hint')} bind:checked={dj.use_votes} />
  {#if dj.use_votes}
    <Field label={t('dj.minimum')}>
      <input
        type="number"
        class="input"
        required
        min="1"
        max="10000"
        bind:value={dj.minimum_votes}
      />
    </Field>
  {/if}
  <h3 class="border-t border-line pt-4 sm:col-span-2">{t('entry.heading')}</h3>
  <Field label={t('entry.mode')} hint={t(`entry.help.${dj.entry.mode}`)}>
    <select class="input" bind:value={dj.entry.mode}>
      {#each ['original', 'conservative', 'smart', 'dj'] as mode (mode)}
        <option value={mode}>{t(`entry.${mode as S['EntryMode']}`)}</option>
      {/each}
    </select>
  </Field>
  {#if dj.entry.mode !== 'original'}
    <Field label="{t('entry.limit')} · {dj.entry.max_skip} s">
      <Range min={0} max={90} step={1} bind:value={dj.entry.max_skip} />
    </Field>
    {#if dj.entry.mode !== 'conservative'}
      <Check label={t('entry.soft')} bind:checked={dj.entry.soft_intros_only} />
    {/if}
    <Check label={t('entry.energy')} bind:checked={dj.entry.follow_energy} />
    {#if dj.entry.follow_energy}
      <Check label={t('entry.keep')} bind:checked={dj.entry.keep_matching} />
    {/if}
    <Check label={t('entry.learn')} hint={t('entry.learn_hint')} bind:checked={dj.entry.learn} />
    <Check label={t('entry.vocals')} bind:checked={dj.entry.avoid_vocals} />
    <Check
      label={t('entry.phrases')}
      hint={t('entry.phrases_hint')}
      bind:checked={dj.entry.align_phrases}
    />
    <p class="hint sm:col-span-2">{t('entry.safety')}</p>
  {/if}
  <h3 class="sm:col-span-2">{t('dj.curves')}</h3>
  <p class="hint -mt-3 sm:col-span-2">{t('dj.curves_hint')}</p>
  {#each dj.energy as curve, i (curve)}
    <div class="grid gap-3 border-l-2 border-line pl-3 sm:col-span-2">
      <div class="grid grid-cols-[1fr_1fr_auto] items-center gap-3">
        <Field label="{t('dj.start')}: {curve.start}">
          <Range min={1} max={10} step={0.5} bind:value={curve.start} />
        </Field>
        <Field label="{t('dj.end')}: {curve.end}">
          <Range min={1} max={10} step={0.5} bind:value={curve.end} />
        </Field>
        <button
          type="button"
          class="icon-btn"
          aria-label={t('remove')}
          onclick={() => dj.energy.splice(i, 1)}
        >
          <Trash2 size={18} />
        </button>
      </div>
      <Windows
        single
        bind:windows={() => [curve.window], (w) => w[0] && (curve.window = full(w[0]))}
        empty=""
      />
    </div>
  {/each}
  <button
    type="button"
    class="btn justify-self-start"
    disabled={dj.energy.length >= 50}
    onclick={() =>
      dj.energy.push({
        start: 4,
        end: 8,
        window: { from: '20:00', to: '23:00', days: [], first_date: null, last_date: null },
      })}
  >
    <Plus size={18} />{t('dj.add')}
  </button>
</section>

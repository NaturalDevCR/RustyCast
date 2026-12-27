<script lang="ts">
  import type { S } from '../../lib/api'
  import { t } from '../../lib/i18n.svelte'
  import Field from '../../ui/Field.svelte'

  type Method = S['SplitMethod']
  let {
    method = $bindable(),
    chapters,
    description,
  }: {
    method: Method
    /** How many a known recording has, and what its site says about it. */
    chapters?: number
    description?: string
  } = $props()

  const KINDS: Method['kind'][] = ['auto', 'chapters', 'tracklist', 'silence', 'interval']
  function choose(kind: Method['kind']) {
    if (kind === 'silence') method = { kind, threshold: -35, length: 1.5, song: 60 }
    else if (kind === 'interval') method = { kind, seconds: 600, around: 0 }
    else if (kind === 'tracklist') method = { kind, text: description ?? null }
    else method = { kind }
  }
  const minutes = $derived(method.kind === 'interval' ? Math.floor(method.seconds / 60) : 0)
  const seconds = $derived(method.kind === 'interval' ? method.seconds % 60 : 0)
</script>

{#snippet number(
  label: string,
  value: number,
  [min, max, step]: [number, number, number],
  set: (value: number) => void,
  hint?: string,
)}
  <Field {label} {hint}>
    <input
      class="input num"
      type="number"
      {min}
      {max}
      {step}
      required
      {value}
      onchange={(e) => {
        if (Number.isFinite(e.currentTarget.valueAsNumber)) set(e.currentTarget.valueAsNumber)
        else e.currentTarget.value = String(value)
      }}
    />
  </Field>
{/snippet}

<Field label={t('split.method')} hint={t(`split.method.${method.kind}.help`)}>
  <select class="input" bind:value={() => method.kind, choose}>
    {#each KINDS as k (k)}
      <option value={k} disabled={k === 'chapters' && chapters === 0}>
        {t(`split.method.${k}`)}{k === 'chapters' && chapters != null ? ` (${chapters})` : ''}
      </option>
    {/each}
  </select>
</Field>
{#if method.kind === 'tracklist' && description != null}
  <Field label={t('split.tracklist')} hint={t('split.tracklist.help')}>
    <textarea
      class="input h-40 py-2"
      bind:value={method.text}
      maxlength="50000"
      placeholder={'0:00 Artist - Title\n3:45 Artist - Title'}></textarea>
  </Field>
{:else if method.kind === 'silence'}
  {const silence = $derived(method)}
  <div class="grid gap-3 sm:grid-cols-3">
    {@render number(
      t('split.threshold'),
      -silence.threshold,
      [15, 60, 1],
      (v) => (method = { ...silence, threshold: -v }),
      t('split.threshold.help'),
    )}
    {@render number(t('split.length'), silence.length, [0.3, 10, 0.1], (length) => {
      method = { ...silence, length }
    })}
    {@render number(t('split.song'), silence.song, [5, 1800, 1], (song) => {
      method = { ...silence, song }
    })}
  </div>
{:else if method.kind === 'interval'}
  {const every = $derived(method)}
  <div class="grid gap-3 sm:grid-cols-3">
    {@render number(t('split.minutes'), minutes, [0, 120, 1], (m) => {
      method = { ...every, seconds: m * 60 + seconds }
    })}
    {@render number(t('split.seconds'), seconds, [0, 59, 1], (s) => {
      method = { ...every, seconds: minutes * 60 + s }
    })}
    {@render number(
      t('split.around'),
      every.around ?? 0,
      [0, 30, 1],
      (around) => (method = { ...every, around }),
      t('split.around.help'),
    )}
  </div>
{/if}

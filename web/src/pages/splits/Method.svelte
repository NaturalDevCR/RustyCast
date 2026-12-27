<script lang="ts">
  import { ScanSearch } from '@lucide/svelte'
  import { untrack } from 'svelte'
  import type { S } from '../../lib/api'
  import { t } from '../../lib/i18n.svelte'
  import Field from '../../ui/Field.svelte'

  let {
    method,
    chapters,
    description,
    busy,
    onlook,
  }: {
    /** The one that found the parts. */
    method: S['SplitMethod']
    chapters: number
    description: string
    busy: boolean
    onlook: (method: S['SplitMethod']) => void
  } = $props()

  type Kind = S['SplitMethod']['kind']
  const KINDS: Kind[] = ['auto', 'chapters', 'tracklist', 'silence', 'interval']
  const start = untrack(() => method)
  let kind = $state<Kind>(start.kind)
  let text = $state((start.kind === 'tracklist' && start.text) || untrack(() => description))
  let silence = $state(
    start.kind === 'silence'
      ? { threshold: -start.threshold, length: start.length, song: start.song }
      : { threshold: 35, length: 1.5, song: 60 },
  )
  const every = start.kind === 'interval' ? start : { seconds: 600, around: 0 }
  let minutes = $state(Math.floor(every.seconds / 60))
  let seconds = $state(every.seconds % 60)
  let around = $state(every.around ?? 0)

  function look(e: SubmitEvent) {
    e.preventDefault()
    if (busy) return
    if (kind === 'tracklist') onlook({ kind, text })
    else if (kind === 'silence') onlook({ kind, ...silence, threshold: -silence.threshold })
    else if (kind === 'interval') onlook({ kind, seconds: minutes * 60 + seconds, around })
    else onlook({ kind })
  }
</script>

<form class="grid gap-3" onsubmit={look}>
  <Field label={t('split.method')} hint={t(`split.method.${kind}.help`)}>
    <select class="input" bind:value={kind}>
      {#each KINDS as k (k)}
        <option value={k} disabled={k === 'chapters' && !chapters}>
          {t(`split.method.${k}`)}{k === 'chapters' ? ` (${chapters})` : ''}
        </option>
      {/each}
    </select>
  </Field>
  {#if kind === 'tracklist'}
    <Field label={t('split.tracklist')} hint={t('split.tracklist.help')}>
      <textarea
        class="input h-40 py-2"
        bind:value={text}
        maxlength="50000"
        placeholder={'0:00 Artist - Title\n3:45 Artist - Title'}></textarea>
    </Field>
  {:else if kind === 'silence'}
    <div class="grid gap-3 sm:grid-cols-3">
      <Field label={t('split.threshold')} hint={t('split.threshold.help')}>
        <input
          class="input num"
          type="number"
          min="15"
          max="60"
          step="1"
          required
          bind:value={silence.threshold}
        />
      </Field>
      <Field label={t('split.length')}>
        <input
          class="input num"
          type="number"
          min="0.3"
          max="10"
          step="0.1"
          required
          bind:value={silence.length}
        />
      </Field>
      <Field label={t('split.song')}>
        <input
          class="input num"
          type="number"
          min="5"
          max="1800"
          step="1"
          required
          bind:value={silence.song}
        />
      </Field>
    </div>
  {:else if kind === 'interval'}
    <div class="grid gap-3 sm:grid-cols-3">
      <Field label={t('split.minutes')}>
        <input
          class="input num"
          type="number"
          min="0"
          max="120"
          step="1"
          required
          bind:value={minutes}
        />
      </Field>
      <Field label={t('split.seconds')}>
        <input
          class="input num"
          type="number"
          min={minutes ? 0 : 10}
          max={minutes >= 120 ? 0 : 59}
          step="1"
          required
          bind:value={seconds}
        />
      </Field>
      <Field label={t('split.around')} hint={t('split.around.help')}>
        <input
          class="input num"
          type="number"
          min="0"
          max="30"
          step="1"
          required
          bind:value={around}
        />
      </Field>
    </div>
  {/if}
  <button class="btn justify-self-start" aria-disabled={busy}>
    <ScanSearch size={18} />{t('split.look')}
  </button>
</form>

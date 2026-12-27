<script lang="ts">
  import type { S } from '../../lib/api'
  import { t } from '../../lib/i18n.svelte'
  import Check from '../../ui/Check.svelte'
  import Field from '../../ui/Field.svelte'
  import NamePattern from '../../ui/NamePattern.svelte'
  import MethodFields from '../splits/MethodFields.svelte'

  /** Whether and how long recordings become several songs. */
  let {
    split = $bindable(),
    name,
  }: {
    split: S['DownloadSplit'] | null | undefined
    /** How other songs are named. The parts are too, until somebody changes it. */
    name: string
  } = $props()

  const usual = () => ({
    method: { kind: 'auto' as const },
    longer_than: 900,
    review: true,
  })
</script>

<Check
  label={t('downloads.split')}
  hint={t('downloads.split.help')}
  bind:checked={() => !!split, (on) => (split = on ? usual() : null)}
/>
{#if split}
  <fieldset class="grid gap-4 border-l-2 border-line pl-4">
    <legend class="sr-only">{t('downloads.split')}</legend>
    <Field label={t('downloads.split.longer')} class="sm:w-60">
      <input
        class="input num"
        type="number"
        min="1"
        max="240"
        step="1"
        required
        value={Math.round((split.longer_than ?? 900) / 60)}
        onchange={(e) => {
          const minutes = Math.round(e.currentTarget.valueAsNumber)
          if (minutes >= 1 && minutes <= 240) split!.longer_than = minutes * 60
          e.currentTarget.value = String(Math.round((split!.longer_than ?? 900) / 60))
        }}
      />
    </Field>
    <MethodFields
      bind:method={() => split!.method ?? { kind: 'auto' }, (method) => (split!.method = method)}
    />
    <Check
      label={t('downloads.split.review')}
      hint={t('downloads.split.review.help')}
      bind:checked={() => split!.review ?? true, (review) => (split!.review = review)}
    />
    <NamePattern
      label={t('downloads.split.name')}
      bind:value={() => split!.name ?? name, (own) => (split!.name = own)}
      numbered
    />
  </fieldset>
{/if}

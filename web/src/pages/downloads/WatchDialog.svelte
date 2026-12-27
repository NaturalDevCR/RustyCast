<script lang="ts">
  import { untrack } from 'svelte'
  import { api, ok, type S } from '../../lib/api'
  import { t } from '../../lib/i18n.svelte'
  import { USUAL } from '../../lib/names'
  import { attempt } from '../../lib/toast.svelte'
  import Dialog from '../../ui/Dialog.svelte'
  import Field from '../../ui/Field.svelte'
  import Options from './Options.svelte'
  import Splitting from './Splitting.svelte'

  /** For a playlist that was just found, or one that is watched already. */
  let {
    found,
    watch,
    options: start,
    onclose,
    ondone,
  }: {
    found?: S['Preview']
    watch?: S['WatchStatus']
    options: S['DownloadOptions']
    onclose: () => void
    ondone: () => void
  } = $props()

  const EVERY = [6, 12, 24, 168] as const
  const id = $props.id()
  // The last options can have a number, which makes no sense here.
  const named = (o: S['DownloadOptions']) => (o.name?.includes('{n}') ? USUAL : o.name)
  let options = $state(
    untrack(() => ({ ...start, name: named(start) }) as Required<S['DownloadOptions']>),
  )
  let every = $state(untrack(() => watch?.every ?? 24))
  let all = $state(false)
  let sending = $state(false)

  /** Somebody may leave a playlist as it is that they could not choose. */
  const changed = () => JSON.stringify(options) !== JSON.stringify(start)

  async function save(e: SubmitEvent) {
    e.preventDefault()
    if (sending) return
    sending = true
    const worked = await attempt(
      () =>
        watch
          ? ok(
              api.PATCH('/api/v1/downloads/watches/{watch}', {
                params: { path: { watch: watch.id } },
                body: { every, ...(changed() ? { options } : {}) },
              }),
            )
          : ok(
              api.POST('/api/v1/downloads/watches', {
                body: { preview: found!.id, all, every, options },
              }),
            ),
      t(watch ? 'watch.saved' : 'watch.added'),
    )
    sending = false
    if (worked) ondone()
  }
</script>

<Dialog title={watch?.title ?? t('watch.new')} {onclose} wide>
  <form id="{id}-form" class="grid gap-4" onsubmit={save}>
    {#if found}
      <p class="hint">{t('watch.help')}</p>
      <fieldset class="grid gap-1">
        <legend class="label">{t('watch.now')}</legend>
        <label class="flex min-h-10 items-center gap-3">
          <input type="radio" name="{id}-all" checked={!all} onchange={() => (all = false)} />
          {t('watch.only_new')}
        </label>
        <label class="flex min-h-10 items-center gap-3">
          <input type="radio" name="{id}-all" checked={all} onchange={() => (all = true)} />
          {t('watch.all', { n: found.songs.length })}
        </label>
      </fieldset>
    {/if}
    {#if found?.incomplete || watch?.incomplete}
      <p class="rounded-lg bg-warn-soft px-4 py-2 text-sm">{t('watch.incomplete.help')}</p>
    {/if}
    <Field label={t('watch.every')} class="sm:w-60">
      <select class="input" bind:value={every}>
        {#each EVERY as hours (hours)}
          <option value={hours}>{t(`watch.every.${hours}`)}</option>
        {/each}
      </select>
    </Field>
    <Options bind:options list={!!found} numbered={false} />
    <Splitting bind:split={options.split} name={options.name} />
    {#if options.playlist != null}
      <p class="rounded-lg bg-warn-soft px-4 py-2 text-sm">{t('watch.unheard')}</p>
    {/if}
    <p class="hint">{t('downloads.rights')}</p>
  </form>
  {#snippet footer()}
    <button class="btn btn-primary" form="{id}-form" aria-disabled={sending}>
      {t(watch ? 'save' : 'watch.start')}
    </button>
  {/snippet}
</Dialog>

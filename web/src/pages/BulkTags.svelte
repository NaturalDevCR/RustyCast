<script lang="ts">
  import { api, ok, type S } from '../lib/api'
  import { t } from '../lib/i18n.svelte'
  import { attempt, toasts } from '../lib/toast.svelte'
  import Dialog from '../ui/Dialog.svelte'
  import Field from '../ui/Field.svelte'

  let { tracks, onclose, ondone }: { tracks: number[]; onclose: () => void; ondone: () => void } =
    $props()
  const FIELDS = ['artist', 'album', 'genre', 'year'] as const
  let values = $state<Record<(typeof FIELDS)[number], string>>({
    artist: '',
    album: '',
    genre: '',
    year: '',
  })

  async function save(e: SubmitEvent) {
    e.preventDefault()
    const tags = {} as S['TagEdit']
    for (const f of FIELDS) if (values[f].trim()) tags[f] = values[f].trim()
    await attempt(async () => {
      const result = await ok(api.POST('/api/v1/tracks/tags', { body: { tracks, tags } }))
      toasts.show(t('tags.changed', { n: result.changed }))
      if (result.failed.length)
        toasts.show(`${t('tags.failed')}: ${result.failed.slice(0, 5).join(', ')}`, true)
      ondone()
      onclose()
    })
  }
</script>

<Dialog title={t('library.tags')} {onclose}>
  <form class="grid gap-4" onsubmit={save}>
    <p class="hint">{t('tags.bulk_hint', { n: tracks.length })}</p>
    {#each FIELDS as f (f)}
      <Field label={t(`track.${f}`)}><input class="input" bind:value={values[f]} /></Field>
    {/each}
    <button class="btn btn-primary justify-self-end">{t('save')}</button>
  </form>
</Dialog>

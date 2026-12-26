<script lang="ts">
  import { api, ok } from '../lib/api'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { route } from '../lib/route.svelte'
  import { attempt } from '../lib/toast.svelte'
  import { free } from '../lib/tree'
  import Check from '../ui/Check.svelte'
  import Dialog from '../ui/Dialog.svelte'
  import Field from '../ui/Field.svelte'

  let { onclose }: { onclose: () => void } = $props()
  let name = $state('')
  let own = $state(true)

  async function folder(station: number) {
    const all = await ok(api.GET('/api/v1/folders'))
    const clean = name.replace(/[\\/:*?"<>|]/g, '-').replace(/^[.\s]+|\s+$/g, '')
    const path = free(
      clean || `Station ${station}`,
      all.map((f) => f.path),
    )
    await ok(api.POST('/api/v1/folders', { body: { path } }))
    await ok(api.PUT('/api/v1/folders/stations', { body: { path, stations: [station] } }))
  }

  async function create(e: SubmitEvent) {
    e.preventDefault()
    await attempt(async () => {
      const station = await ok(api.POST('/api/v1/stations', { body: { name } }))
      live.update(station)
      if (own) await folder(station.id)
      onclose()
      route.go(`/s/${station.id}/playlists`)
    })
  }
</script>

<Dialog title={t('station.new')} {onclose}>
  <form class="grid gap-4" onsubmit={create}>
    <Field label={t('name')} hint={t('station.name_hint')}>
      <!-- svelte-ignore a11y_autofocus -->
      <input class="input" bind:value={name} required maxlength="60" autofocus />
    </Field>
    <Check label={t('station.folder')} hint={t('station.folder_hint')} bind:checked={own} />
    <button class="btn btn-primary justify-self-end">{t('create')}</button>
  </form>
</Dialog>

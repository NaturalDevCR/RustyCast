<script lang="ts">
  import { api, ok } from '../lib/api'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { route } from '../lib/route.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Dialog from '../ui/Dialog.svelte'
  import Field from '../ui/Field.svelte'

  let { onclose }: { onclose: () => void } = $props()
  let name = $state('')

  async function create(e: SubmitEvent) {
    e.preventDefault()
    await attempt(async () => {
      const station = await ok(api.POST('/api/v1/stations', { body: { name } }))
      live.update(station)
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
    <button class="btn btn-primary justify-self-end">{t('create')}</button>
  </form>
</Dialog>

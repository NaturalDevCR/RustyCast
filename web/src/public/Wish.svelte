<script lang="ts">
  import { Send } from '@lucide/svelte'
  import { api, ok } from '../lib/api'
  import { t } from '../lib/i18n.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Field from '../ui/Field.svelte'

  let {
    slug,
    token,
    search,
    ondone,
    onclose,
  }: {
    slug: string
    token?: string
    /** What was looked for in vain. */
    search: string
    ondone: () => void
    onclose: () => void
  } = $props()

  // svelte-ignore state_referenced_locally
  let title = $state(search)
  let artist = $state('')
  let note = $state('')
  let busy = $state(false)

  async function send(e: SubmitEvent) {
    e.preventDefault()
    busy = true
    const params = { path: { station: slug }, query: { token } }
    const body = { title, artist, note }
    const sent = await attempt(
      () => ok(api.POST('/api/v1/public/{station}/wishes', { params, body })),
      t('public.requested', { title: title.trim() }),
    )
    busy = false
    if (sent) ondone()
  }
</script>

<form class="panel grid gap-4 p-4" onsubmit={send} aria-label={t('wish.ask')}>
  <p class="hint">{t('wish.help')}</p>
  <Field label={t('track.title')}>
    <!-- svelte-ignore a11y_autofocus -->
    <input class="input" bind:value={title} maxlength="200" required autofocus />
  </Field>
  <Field label={t('track.artist')}>
    <input class="input" bind:value={artist} maxlength="200" />
  </Field>
  <Field label={t('wish.note')}>
    <input class="input" bind:value={note} maxlength="500" placeholder={t('wish.note_hint')} />
  </Field>
  <div class="flex justify-end gap-2">
    <button type="button" class="btn btn-quiet" onclick={onclose}>{t('cancel')}</button>
    <button class="btn btn-primary" disabled={busy}><Send size={18} />{t('wish.send')}</button>
  </div>
</form>

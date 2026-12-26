<script lang="ts">
  import { api, ok, type S } from '../lib/api'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Dialog from '../ui/Dialog.svelte'
  import Empty from '../ui/Empty.svelte'

  let {
    playlist,
    onclose,
    onsaved,
  }: { playlist: S['Playlist']; onclose: () => void; onsaved: () => Promise<void> } = $props()

  const others = $derived(live.list.filter((s) => s.id !== playlist.station))

  /** The other station begins with the same settings. After that, they are independent. */
  const share = (station: S['StationStatus']) =>
    attempt(
      async () => {
        const { name, enabled, settings, id } = playlist
        const params = { path: { station: station.id } }
        const body = { name, enabled, settings, source: id }
        await ok(api.POST('/api/v1/stations/{station}/playlists', { params, body }))
        await onsaved()
      },
      t('share.done', { name: station.name }),
    )
</script>

<Dialog title={t('share')} {onclose}>
  <p class="hint">{t('share.hint')}</p>
  <ul class="grid gap-1">
    {#each others as s (s.id)}
      {const link = $derived(playlist.shared_with.find((l) => l.station === s.id))}
      <li class="flex min-h-11 items-center gap-3 border-b border-line last:border-0">
        <span class="min-w-0 grow truncate font-medium">{s.name}</span>
        {#if link}
          <a class="btn btn-quiet" href="/s/{s.id}/playlists/{link.playlist}" onclick={onclose}>
            {link.name}
          </a>
        {:else}
          <button class="btn" aria-label="{t('share')}: {s.name}" onclick={() => share(s)}>
            {t('share')}
          </button>
        {/if}
      </li>
    {:else}
      <li><Empty text={t('share.alone')} /></li>
    {/each}
  </ul>
</Dialog>

<script lang="ts">
  import { api, ok, type S } from '../lib/api'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Dialog from '../ui/Dialog.svelte'
  import Empty from '../ui/Empty.svelte'

  /** The playlists of one song or one folder, and why it belongs to them. */
  let {
    name,
    entry,
    onclose,
  }: { name: string; entry: { track: number } | { folder: string }; onclose: () => void } = $props()

  type Found = Pick<S['TrackPlaylist'], 'playlist' | 'station' | 'name' | 'enabled'> & {
    why: string[]
  }
  let found = $state.raw<Found[] | null>(null)

  const title = (folder: string) => folder || t('library.root')
  const ofSong = (p: S['TrackPlaylist']): Found => ({
    ...p,
    why: [
      ...(p.listed ? [t('connections.listed')] : []),
      ...(p.folder != null ? [t('connections.folder', { name: title(p.folder) })] : []),
      ...(p.rules ? [t('connections.rules')] : []),
    ],
  })
  const ofFolder = (p: S['FolderPlaylist'], path: string): Found => ({
    ...p,
    why: [
      ...(p.folder == null
        ? [t('connections.some')]
        : p.folder === path
          ? [t('connections.whole')]
          : [t('connections.folder', { name: title(p.folder) })]),
      t('tracks.n', { n: p.tracks }),
    ],
  })

  $effect(() => {
    void [live.libraryVersion, ...live.playlists.values()]
    const wanted = entry
    let gone = false
    attempt(async () => {
      const body = 'track' in wanted ? { tracks: [wanted.track] } : { folders: [wanted.folder] }
      const answer = await ok(api.POST('/api/v1/library/playlists', { body }))
      if (gone) return
      found =
        'track' in wanted
          ? (answer.tracks[0]?.playlists ?? []).map(ofSong)
          : (answer.folders[0]?.playlists ?? []).map((p) => ofFolder(p, wanted.folder))
    })
    return () => (gone = true)
  })
</script>

<Dialog title={t('connections.of', { name })} {onclose}>
  {#if found?.length}
    <ul class="grid gap-1">
      {#each found as p (p.playlist)}
        <li>
          <a
            href="/s/{p.station}/playlists/{p.playlist}"
            class="grid gap-0.5 rounded-lg px-3 py-2 hover:bg-ink/5"
          >
            <span class="flex items-center gap-2">
              <span class="min-w-0 truncate font-medium">{p.name}</span>
              {#if !p.enabled}<span class="tag">{t('disabled')}</span>{/if}
              <span class="hint ml-auto shrink-0">{live.stations.get(p.station)?.name}</span>
            </span>
            <span class="hint">{p.why.join(' · ')}</span>
          </a>
        </li>
      {/each}
    </ul>
  {:else if found}
    <Empty text={t('connections.none')} />
  {/if}
</Dialog>

<script lang="ts">
  import { api, ok, type S } from '../lib/api'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Dialog from '../ui/Dialog.svelte'
  import Empty from '../ui/Empty.svelte'

  let { tracks, onclose, ondone }: { tracks: number[]; onclose: () => void; ondone: () => void } =
    $props()
  let lists = $state.raw<[S['StationStatus'], S['Playlist'][]][] | null>(null)

  attempt(async () => {
    lists = await Promise.all(
      live.list.map(async (s) => {
        const params = { path: { station: s.id } }
        const own = await ok(api.GET('/api/v1/stations/{station}/playlists', { params }))
        return [s, own] as [S['StationStatus'], S['Playlist'][]]
      }),
    )
  })

  const add = (p: S['Playlist']) =>
    attempt(
      async () => {
        const params = { path: { station: p.station, playlist: p.id } }
        const path = '/api/v1/stations/{station}/playlists/{playlist}/tracks'
        await ok(api.POST(path, { params, body: { tracks } }))
        ondone()
        onclose()
      },
      t('playlist.added_n', { n: tracks.length, name: p.name }),
    )
</script>

<Dialog title={t('library.to_playlist')} {onclose}>
  {#each lists ?? [] as [station, own] (station.id)}
    {#if own.length}
      <section class="grid gap-1">
        <h3>{station.name}</h3>
        {#each own as p (p.id)}
          <button class="btn w-full justify-start!" onclick={() => add(p)}>
            {p.name}<span class="num hint ml-auto">{p.tracks}</span>
          </button>
        {/each}
      </section>
    {/if}
  {/each}
  {#if lists?.every(([, own]) => !own.length)}<Empty text={t('playlists.empty')} />{/if}
</Dialog>

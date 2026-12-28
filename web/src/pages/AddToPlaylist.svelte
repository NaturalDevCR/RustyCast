<script lang="ts">
  import { api, ok, type S } from '../lib/api'
  import { span } from '../lib/format'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Dialog from '../ui/Dialog.svelte'
  import Empty from '../ui/Empty.svelte'

  let {
    tracks,
    folders = [],
    title = t('library.to_playlist'),
    except,
    onclose,
    ondone,
  }: {
    tracks: number[]
    /** Everything in them belongs to the list from now on. */
    folders?: string[]
    title?: string
    /** A list that is not offered. */
    except?: number
    onclose: () => void
    ondone: () => unknown
  } = $props()
  let lists = $state.raw<[S['StationStatus'], S['Playlist'][]][] | null>(null)

  attempt(async () => {
    lists = await Promise.all(
      live.list.map(async (s) => {
        const params = { path: { station: s.id } }
        const own = await ok(api.GET('/api/v1/stations/{station}/playlists', { params }))
        // The tracks of a shared list are changed at its origin.
        return [s, own.filter((p) => !p.source && p.id !== except)] as [
          S['StationStatus'],
          S['Playlist'][],
        ]
      }),
    )
  })

  const add = (p: S['Playlist']) =>
    attempt(
      async () => {
        const params = { path: { station: p.station, playlist: p.id } }
        const path = '/api/v1/stations/{station}/playlists/{playlist}' as const
        if (tracks.length) await ok(api.POST(`${path}/tracks`, { params, body: { tracks } }))
        if (folders.length) {
          const body = { folders: [...new Set([...p.folders, ...folders])] }
          await ok(api.PUT(`${path}/folders`, { params, body }))
        }
        await ondone()
        onclose()
      },
      t('playlist.added_n', { n: tracks.length + folders.length, name: p.name }),
    )
</script>

<Dialog {title} {onclose}>
  {#each lists ?? [] as [station, own] (station.id)}
    {#if own.length}
      <section class="grid gap-1">
        <h3>{station.name}</h3>
        {#each own as p (p.id)}
          <button class="btn w-full justify-start!" onclick={() => add(p)}>
            {p.name}
            <span class="num hint ml-auto">
              {p.tracks}{p.tracks ? ` · ${span(p.seconds)}` : ''}
            </span>
          </button>
        {/each}
      </section>
    {/if}
  {/each}
  {#if lists?.every(([, own]) => !own.length)}<Empty text={t('playlists.empty')} />{/if}
</Dialog>

<script lang="ts">
  import { Headphones, Square, Trash2 } from '@lucide/svelte'
  import { api, ok, type S } from '../lib/api'
  import { monitor } from '../lib/audio.svelte'
  import { bytes, clock, song } from '../lib/format'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Dialog from '../ui/Dialog.svelte'
  import Empty from '../ui/Empty.svelte'

  let { onclose }: { onclose: () => void } = $props()
  let groups = $state.raw<S['DuplicateGroup'][] | null>(null)

  $effect(() => {
    void live.libraryVersion
    attempt(async () => (groups = await ok(api.GET('/api/v1/duplicates'))))
  })

  const without = (g: S['DuplicateGroup']) => (groups = groups?.filter((x) => x !== g) ?? null)
  const dismiss = (g: S['DuplicateGroup']) =>
    attempt(async () => {
      const tracks = g.tracks.map((x) => x.id)
      await ok(api.POST('/api/v1/duplicates/dismiss', { body: { tracks } }))
      without(g)
    })
  const trash = (g: S['DuplicateGroup'], track: S['Track']) =>
    attempt(async () => {
      await ok(api.POST('/api/v1/tracks/trash', { body: { tracks: [track.id] } }))
      const rest = { ...g, tracks: g.tracks.filter((x) => x !== track) }
      groups = groups?.map((x) => (x === g ? rest : x)).filter((x) => x.tracks.length > 1) ?? null
    }, t('library.trashed'))
</script>

<Dialog title={t('duplicates')} {onclose} wide>
  <p class="hint">{t('duplicates.help')}</p>
  {#each groups ?? [] as g (g.tracks[0]!.id)}
    <section class="rounded-md border border-line bg-raised">
      <div class="flex items-center justify-between gap-2 px-3 py-1">
        <span class="font-medium">
          {g.exact
            ? t('duplicates.exact')
            : t('duplicates.similar', { n: Math.round(g.similarity * 100) })}
        </span>
        <button class="btn btn-quiet" onclick={() => dismiss(g)}>{t('duplicates.dismiss')}</button>
      </div>
      <ul>
        {#each g.tracks as track (track.id)}
          <li class="flex items-center gap-2 border-t border-line py-1.5 pr-1 pl-3">
            <div class="min-w-0 grow">
              <div class="truncate font-medium">{song(track)}</div>
              <div class="hint break-all">{track.path}</div>
              <div class="num hint">{clock(track.duration)} · {bytes(track.size)}</div>
            </div>
            <button
              class="icon-btn"
              aria-label="{t('listen.here')}: {track.path}"
              onclick={() => monitor.toggleTrack(track.id, song(track))}
            >
              {#if monitor.track?.id === track.id}<Square size={18} />{:else}<Headphones
                  size={18}
                />{/if}
            </button>
            <button
              class="icon-btn"
              title={t('library.trash')}
              aria-label="{t('library.trash')}: {track.path}"
              onclick={() => trash(g, track)}
            >
              <Trash2 size={18} />
            </button>
          </li>
        {/each}
      </ul>
    </section>
  {:else}
    {#if groups}<Empty text={t('duplicates.none')} />{/if}
  {/each}
</Dialog>

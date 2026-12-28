<script lang="ts">
  import { ListPlus, ListStart, Plus } from '@lucide/svelte'
  import { api, ok, type S } from '../lib/api'
  import { clock } from '../lib/format'
  import { t } from '../lib/i18n.svelte'
  import Cover from './Cover.svelte'
  import Dialog from './Dialog.svelte'
  import Empty from './Empty.svelte'

  let {
    title,
    station,
    onclose,
    onpick,
    first = false,
    search = $bindable(''),
  }: {
    title: string
    /** Only offer what this station may use. */
    station: number
    onclose: () => void
    onpick: (track: S['Track'], first: boolean) => void
    /** Offer to put a track in front. */
    first?: boolean
    /** What to look for to begin with. */
    search?: string
  } = $props()

  let tracks = $state.raw<S['Track'][] | null>(null)

  $effect(() => {
    const query = { search, station, limit: 60 }
    const timer = setTimeout(async () => {
      const page = await ok(api.GET('/api/v1/tracks', { params: { query } })).catch(() => null)
      if (query.search === search) tracks = page?.tracks.filter((x) => !x.missing) ?? []
    }, 150)
    return () => clearTimeout(timer)
  })
</script>

<Dialog {title} {onclose} wide>
  <!-- svelte-ignore a11y_autofocus -->
  <input
    type="search"
    class="input"
    autofocus
    bind:value={search}
    placeholder={t('library.search')}
    aria-label={t('library.search')}
  />
  <ul class="grid min-h-60 content-start">
    {#each tracks ?? [] as track (track.id)}
      <li class="flex items-center gap-3 border-b border-line py-2 last:border-0">
        <Cover
          src={track.has_artwork ? `/api/v1/tracks/${track.id}/artwork` : null}
          seed={track.artist || track.title}
          size="size-10"
        />
        <div class="min-w-0 grow">
          <div class="truncate font-medium">{track.title}</div>
          <div class="hint truncate">{track.artist || '–'}</div>
        </div>
        <span class="num hint">{clock(track.duration)}</span>
        {#if first}
          <button
            class="icon-btn"
            title={t('queue.first')}
            aria-label="{t('queue.first')}: {track.title}"
            onclick={() => onpick(track, true)}
          >
            <ListStart size={20} />
          </button>
          <button
            class="icon-btn"
            title={t('queue.last')}
            aria-label="{t('queue.last')}: {track.title}"
            onclick={() => onpick(track, false)}
          >
            <ListPlus size={20} />
          </button>
        {:else}
          <button
            class="icon-btn"
            title={t('add')}
            aria-label="{t('add')}: {track.title}"
            onclick={() => onpick(track, false)}
          >
            <Plus size={20} />
          </button>
        {/if}
      </li>
    {:else}
      {#if tracks}<Empty text={t('library.nothing')} />{/if}
    {/each}
  </ul>
</Dialog>

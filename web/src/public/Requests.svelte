<script lang="ts">
  import { MessageCirclePlus, Plus } from '@lucide/svelte'
  import { api, ok, type S } from '../lib/api'
  import { t } from '../lib/i18n.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Cover from '../ui/Cover.svelte'
  import Dialog from '../ui/Dialog.svelte'
  import Wish from './Wish.svelte'

  let {
    slug,
    token,
    missing,
    onclose,
  }: {
    slug: string
    token?: string
    /** Songs that the station does not have can be asked for as well. */
    missing: boolean
    onclose: () => void
  } = $props()
  const PATH = '/api/v1/public/{station}/requests'
  const params = $derived({ path: { station: slug }, query: { token } })

  let search = $state('')
  let tracks = $state.raw<S['PublicTrack'][]>([])
  let total = $state(0)
  let mine = $state.raw<S['PublicRequest'][]>([])
  let wishes = $state.raw<S['PublicWish'][]>([])
  let wishing = $state(false)
  let busy = $state(false)

  async function find(offset = 0) {
    const text = search.trim()
    const query = { search: text, offset, token }
    const path = { station: slug }
    const page = await ok(api.GET('/api/v1/public/{station}/tracks', { params: { path, query } }))
    if (text !== search.trim()) return
    tracks = offset ? [...tracks, ...page.tracks] : page.tracks
    total = page.total
  }
  $effect(() => {
    void search
    const timer = setTimeout(() => find().catch(() => {}), 200)
    return () => clearTimeout(timer)
  })
  const refresh = async () => {
    mine = await ok(api.GET(PATH, { params }))
    if (missing) wishes = await ok(api.GET('/api/v1/public/{station}/wishes', { params }))
  }
  $effect(() => {
    refresh().catch(() => {})
    const timer = setInterval(() => document.hidden || refresh().catch(() => {}), 10_000)
    return () => clearInterval(timer)
  })
  async function request(track: S['PublicTrack']) {
    busy = true
    await attempt(
      async () => {
        await ok(api.POST(PATH, { params, body: { track: track.id } }))
        await refresh()
      },
      t('public.requested', { title: track.title }),
    )
    busy = false
  }
</script>

<Dialog title={t('public.request')} {onclose}>
  {#if mine.length || wishes.length}
    <ul class="panel" aria-label={t('public.mine')}>
      {#each mine as r (r.id)}
        <li class="flex items-center gap-3 border-b border-line px-4 py-2 last:border-0">
          <span class="min-w-0 grow truncate">{r.title}</span>
          <span class="tag">{t(`request.${r.status}`)}</span>
        </li>
      {/each}
      {#each wishes as w (w.id)}
        <li class="flex items-center gap-3 border-b border-line px-4 py-2 last:border-0">
          <span class="min-w-0 grow truncate">{w.title}</span>
          <span class="tag">{t(`wish.${w.status}`)}</span>
        </li>
      {/each}
    </ul>
  {/if}
  <input
    type="search"
    class="input sticky top-0 z-10"
    bind:value={search}
    placeholder={t('library.search')}
    aria-label={t('library.search')}
  />
  <!-- As tall with few results as with many. -->
  <ul class="min-h-[50dvh]">
    {#each tracks as track (track.id)}
      <li class="flex items-center gap-3 border-t border-line py-2">
        <Cover src={track.artwork} seed={track.artist || track.title} />
        <span class="min-w-0 grow">
          <span class="block truncate font-medium">{track.title}</span>
          <span class="hint block truncate">{track.artist}</span>
        </span>
        <button
          class="btn rounded-full!"
          disabled={busy}
          onclick={() => request(track)}
          aria-label="{t('public.ask')}: {track.title}"
        >
          <Plus size={18} />{t('public.ask')}
        </button>
      </li>
    {:else}
      <li class="hint py-4">{t('library.nothing')}</li>
    {/each}
    {#if missing && search.trim() && tracks.length >= total}
      <li class="border-t border-line py-4">
        {#if wishing}
          <Wish
            {slug}
            {token}
            search={search.trim()}
            onclose={() => (wishing = false)}
            ondone={() => {
              wishing = false
              search = ''
              refresh().catch(() => {})
            }}
          />
        {:else}
          <button class="btn w-full" onclick={() => (wishing = true)}>
            <MessageCirclePlus size={18} />{t('wish.ask')}
          </button>
        {/if}
      </li>
    {/if}
  </ul>
  {#if tracks.length < total}
    <button class="btn justify-self-center" onclick={() => find(tracks.length)}>
      {t('more')}
    </button>
  {/if}
</Dialog>

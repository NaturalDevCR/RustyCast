<script lang="ts">
  import { Plus } from '@lucide/svelte'
  import { api, ok, type S } from '../lib/api'
  import { span } from '../lib/format'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { route } from '../lib/route.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Empty from '../ui/Empty.svelte'
  import { kindText } from '../ui/kind'
  import { colorOf } from '../ui/state'
  import PlaylistDialog from './PlaylistDialog.svelte'

  let { id }: { id: number } = $props()
  let list = $state.raw<S['Playlist'][] | null>(null)
  let creating = $state(false)

  $effect(() => {
    void live.libraryVersion
    const params = { path: { station: id } }
    attempt(
      async () => (list = await ok(api.GET('/api/v1/stations/{station}/playlists', { params }))),
    )
  })
</script>

<header class="flex flex-wrap items-center justify-between gap-3">
  <h1>{t('nav.playlists')}</h1>
  {#if live.can('manager')}
    <button class="btn btn-primary" onclick={() => (creating = true)}>
      <Plus size={18} />{t('playlist.new')}
    </button>
  {/if}
</header>
<p class="hint max-w-prose">{t('playlists.help')}</p>
<ul class="panel">
  {#each list ?? [] as p (p.id)}
    <li class="border-b border-line last:border-0">
      <a
        href="/s/{id}/playlists/{p.id}"
        class="flex items-center gap-4 px-4 py-3 hover:bg-raised {p.enabled ? '' : 'opacity-60'}"
      >
        <span class="h-9 w-1.5 shrink-0 rounded-full" style:background={colorOf(p)}></span>
        <span class="min-w-0 grow">
          <span class="block truncate text-lg font-medium">{p.name}</span>
          <span class="hint">{kindText(p.settings.kind)}</span>
        </span>
        <span class="flex flex-wrap justify-end gap-1 max-sm:hidden">
          {#if !p.enabled}<span class="tag">{t('disabled')}</span>{/if}
          {#if p.settings.windows?.length}<span class="tag">{t('playlist.timed')}</span>{/if}
          {#if p.settings.jingle}<span class="tag">{t('jingle')}</span>{/if}
        </span>
        <span class="num hint w-24 text-right">
          {t('tracks.n', { n: p.tracks })}<br />{span(p.seconds)}
        </span>
      </a>
    </li>
  {:else}
    {#if list}<li><Empty text={t('playlists.empty')} /></li>{/if}
  {/each}
</ul>
{#if creating}
  <PlaylistDialog
    station={id}
    onclose={() => (creating = false)}
    onsaved={(p) => p && route.go(`/s/${id}/playlists/${p.id}`)}
  />
{/if}

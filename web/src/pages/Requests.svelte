<script lang="ts">
  import { Check, ExternalLink, X } from '@lucide/svelte'
  import { api, ok, type S } from '../lib/api'
  import { dateTime } from '../lib/format'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Empty from '../ui/Empty.svelte'
  import Wishes from './Wishes.svelte'

  let { id }: { id: number } = $props()
  const station = $derived(live.stations.get(id)!)
  let list = $state.raw<S['SongRequest'][] | null>(null)
  let enabled = $state(true)
  let missing = $state(false)

  $effect(() => {
    void live.requests.get(id)
    const params = { path: { station: id } }
    attempt(async () => {
      list = await ok(api.GET('/api/v1/stations/{station}/requests', { params }))
      const s = await ok(api.GET('/api/v1/stations/{station}/settings', { params }))
      enabled = s.settings.requests?.enabled ?? false
      missing = enabled && (s.settings.requests?.missing ?? false)
    })
  })

  const params = (r: S['SongRequest']) => ({
    params: { path: { station: id, request: r.id } },
  })
  const approve = (r: S['SongRequest']) =>
    attempt(() => ok(api.POST('/api/v1/stations/{station}/requests/{request}/approve', params(r))))
  const reject = (r: S['SongRequest']) =>
    attempt(() => ok(api.POST('/api/v1/stations/{station}/requests/{request}/reject', params(r))))

  const open = (r: S['SongRequest']) => r.status === 'pending' || r.status === 'approved'
</script>

<header class="flex flex-wrap items-center justify-between gap-3">
  <h1>{t('nav.requests')}</h1>
  {#if station.page}
    <a class="btn" href={station.page} target="_blank">
      <ExternalLink size={18} />{t('address.page')}
    </a>
  {/if}
</header>
{#if !enabled}
  <p class="flex flex-wrap items-center gap-3 rounded-md bg-warn-soft px-4 py-2">
    {t('requests.disabled')}
    {#if live.can('manager')}
      <a class="underline" href="/s/{id}/settings">{t('nav.settings')}</a>
    {/if}
  </p>
{/if}
{#snippet row(r: S['SongRequest'])}
  <li class="flex flex-wrap items-center gap-3 border-t border-line px-4 py-2">
    <div class="min-w-0 grow basis-40">
      <div class="truncate font-medium">{r.title}</div>
      <div class="hint truncate">{r.artist || '–'}</div>
    </div>
    <span class="tag">{t(`request.${r.status}`)}</span>
    <span class="num hint">{dateTime(r.created_at)} · {r.ip}</span>
    {#if open(r)}
      {#if r.status === 'pending'}
        <button class="btn" onclick={() => approve(r)}><Check size={18} />{t('approve')}</button>
      {/if}
      <button class="btn btn-bad" onclick={() => reject(r)}><X size={18} />{t('reject')}</button>
    {/if}
  </li>
{/snippet}
{#if list}
  <section class="panel">
    <h2 class="px-4 py-3">{t('requests.waiting')}</h2>
    <ul>
      {#each list.filter(open) as r (r.id)}{@render row(r)}{:else}
        <li class="border-t border-line"><Empty text={t('requests.empty')} /></li>
      {/each}
    </ul>
  </section>
  <Wishes {id} enabled={missing} />
  {#if list.some((r) => !open(r))}
    <section class="panel">
      <h2 class="px-4 py-3">{t('requests.done')}</h2>
      <ul>
        {#each list.filter((r) => !open(r)) as r (r.id)}{@render row(r)}{/each}
      </ul>
    </section>
  {/if}
{/if}

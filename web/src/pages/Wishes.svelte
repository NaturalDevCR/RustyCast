<script lang="ts">
  import { Check, Search, Users, X } from '@lucide/svelte'
  import { api, ok, type S } from '../lib/api'
  import { dateTime } from '../lib/format'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Empty from '../ui/Empty.svelte'
  import TrackPicker from '../ui/TrackPicker.svelte'

  let { id, enabled }: { id: number; enabled: boolean } = $props()
  let list = $state.raw<S['OpenWish'][] | null>(null)
  let picking = $state.raw<S['OpenWish'] | null>(null)

  $effect(() => {
    // The library may have one of them by now.
    void [live.requests.get(id), live.libraryVersion]
    const params = { path: { station: id } }
    ok(api.GET('/api/v1/stations/{station}/wishes', { params })).then(
      (x) => (list = x),
      console.error,
    )
  })
  const open = $derived(list?.filter((w) => w.status === 'open') ?? [])
  const done = $derived(list?.filter((w) => w.status !== 'open').slice(0, 20) ?? [])

  const params = (w: S['OpenWish']) => ({ path: { station: id, wish: w.id } })
  const fulfil = (w: S['OpenWish'], track: number) =>
    attempt(
      () =>
        ok(
          api.POST('/api/v1/stations/{station}/wishes/{wish}/fulfil', {
            params: params(w),
            body: { track },
          }),
        ),
      t('wish.fulfilled'),
    )
  const reject = (w: S['OpenWish']) =>
    attempt(() =>
      ok(api.POST('/api/v1/stations/{station}/wishes/{wish}/reject', { params: params(w) })),
    )
  const wanted = (w: S['OpenWish']) => (w.artist ? `${w.artist} - ${w.title}` : w.title)
</script>

{#if enabled || list?.length}
  <section class="panel" aria-label={t('wishes')}>
    <div class="px-4 py-3">
      <h2>{t('wishes')}</h2>
      <p class="hint">{t('wishes.help')}</p>
    </div>
    <ul>
      {#each open as w (w.id)}
        <li class="grid gap-2 border-t border-line px-4 py-3">
          <div class="flex flex-wrap items-center gap-3">
            <div class="min-w-0 grow basis-48">
              <div class="truncate font-medium">{w.title}</div>
              <div class="hint truncate">{w.artist || '–'}</div>
            </div>
            <span class="tag gap-1"><Users size={12} />{t('wish.guests', { n: w.guests })}</span>
            <span class="num hint">{dateTime(w.created_at)}</span>
          </div>
          {#each w.notes as note, i (i)}
            <p class="border-l-2 border-line pl-3 text-sm break-words text-soft">{note}</p>
          {/each}
          {#if w.found}
            {const found = $derived(w.found)}
            <div class="flex flex-wrap items-center gap-2 rounded-lg bg-accent-soft px-3 py-2">
              <span class="min-w-0 grow basis-48 text-sm">
                {t('wish.found')}
                <b class="font-medium">{found.title}</b>{found.artist && ` · ${found.artist}`}
              </span>
              <button class="btn" onclick={() => fulfil(w, found.track)}>
                <Check size={18} />{t('wish.this_one')}
              </button>
            </div>
          {/if}
          <div class="flex flex-wrap gap-2">
            {#if live.status?.downloads}
              <a class="btn" href="/downloads?search={encodeURIComponent(wanted(w))}">
                <Search size={18} />{t('wish.search')}
              </a>
            {/if}
            <button class="btn" onclick={() => (picking = w)}>
              <Check size={18} />{t('wish.have')}
            </button>
            <button class="btn btn-bad" onclick={() => reject(w)}>
              <X size={18} />{t('reject')}
            </button>
          </div>
        </li>
      {:else}
        {#if list}<li class="border-t border-line"><Empty text={t('wishes.empty')} /></li>{/if}
      {/each}
      {#each done as w (w.id)}
        <li class="flex flex-wrap items-center gap-3 border-t border-line px-4 py-2">
          <div class="min-w-0 grow basis-40">
            <div class="truncate">{w.title}</div>
            <div class="hint truncate">{w.artist || '–'}</div>
          </div>
          <span class="tag">{t(`wish.${w.status}`)}</span>
        </li>
      {/each}
    </ul>
  </section>
{/if}
{#if picking}
  {const w = $derived(picking)}
  <TrackPicker
    title={t('wish.which', { title: w.title })}
    station={id}
    search={w.title}
    onclose={() => (picking = null)}
    onpick={async (track) => {
      if (await fulfil(w, track.id)) picking = null
    }}
  />
{/if}

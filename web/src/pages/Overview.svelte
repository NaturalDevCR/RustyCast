<script lang="ts">
  import { Headphones, Pause, Play, Plus, SkipForward, Square } from '@lucide/svelte'
  import { api, ok, type S } from '../lib/api'
  import { monitor } from '../lib/audio.svelte'
  import { clock } from '../lib/format'
  import { lang, t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Ambient from '../ui/Ambient.svelte'
  import Cover from '../ui/Cover.svelte'
  import Empty from '../ui/Empty.svelte'
  import SongValues from '../ui/SongValues.svelte'
  import StateDot from '../ui/StateDot.svelte'

  let { oncreate }: { oncreate: () => void } = $props()

  const path = (s: S['StationStatus']) => ({ params: { path: { station: s.id } } })
  const pause = (s: S['StationStatus']) =>
    attempt(() =>
      ok(
        s.paused
          ? api.POST('/api/v1/stations/{station}/resume', path(s))
          : api.POST('/api/v1/stations/{station}/pause', path(s)),
      ),
    )
  const skip = (s: S['StationStatus']) =>
    attempt(() => ok(api.POST('/api/v1/stations/{station}/skip', path(s))))
</script>

<header class="flex flex-wrap items-end justify-between gap-3">
  <h1>{t('nav.overview')}</h1>
  {#if live.library}
    <p class="hint num">
      {t('library.summary', {
        tracks: live.library.tracks,
        hours: (live.library.seconds / 3600).toLocaleString(lang.code, {
          maximumFractionDigits: 1,
        }),
      })}
      {#if live.library.pending}
        {t('library.pending', { n: live.library.pending })}{/if}
    </p>
  {/if}
</header>
<ul class="grid gap-4 sm:grid-cols-[repeat(auto-fill,minmax(20rem,1fr))]">
  {#each live.list as s (s.id)}
    {const at = $derived(live.position(s.id))}
    {const seed = $derived(s.now ? s.now.artist || s.now.title : s.name)}
    <li class="panel overflow-hidden">
      <Ambient src={s.now?.artwork} {seed} class="p-4">
        <div class="flex items-center justify-between gap-3">
          <a
            href="/s/{s.id}"
            class="truncate text-base font-semibold tracking-tight hover:underline"
          >
            {s.name}
          </a>
          <StateDot station={s} text />
        </div>
        <a href="/s/{s.id}" class="mt-4 flex items-center gap-4" tabindex="-1" aria-hidden="true">
          <Cover src={s.now?.artwork} {seed} size="size-20" round="rounded-lg shadow-lg" />
          <span class="min-w-0">
            <span class="line-clamp-2 text-lg leading-snug font-semibold tracking-tight">
              {s.now?.title ?? '–'}
            </span>
            <span class="block truncate text-soft">{s.now?.artist}</span>
            {#if s.now}<SongValues song={s.now} class="block text-xs text-soft" />{/if}
            {#if s.manual ?? s.mood}<span class="tag mt-1">{s.manual?.name ?? s.mood}</span>{/if}
          </span>
        </a>
        <div class="mt-4 h-1 overflow-hidden rounded-full bg-ink/12">
          <div
            class="h-full rounded-full bg-ink"
            style:width="{s.now?.duration ? (at / s.now.duration) * 100 : 0}%"
          ></div>
        </div>
        <div class="num mt-1.5 flex justify-between text-xs text-soft">
          <span>{s.now ? clock(at) : ' '}</span><span>{s.now ? clock(s.now.duration) : ''}</span>
        </div>
      </Ambient>
      <div class="flex items-center gap-1 border-t border-line px-3 py-2">
        <button
          class="btn rounded-full!"
          onclick={() => monitor.toggleStation(s)}
          disabled={!s.enabled}
          aria-label="{t(monitor.station === s.id ? 'listen.stop' : 'listen.here')}: {s.name}"
        >
          {#if monitor.station === s.id}<Square size={14} fill="currentColor" />{:else}<Headphones
              size={16}
            />{/if}
          {t('listen')}
        </button>
        <span class="num ml-2 grow text-sm text-soft">
          {t('listeners.n', { n: s.listeners })}
        </span>
        {#if live.can('operator')}
          <button
            class="icon-btn"
            onclick={() => pause(s)}
            disabled={!s.enabled}
            title={t(s.paused ? 'resume' : 'pause')}
            aria-label="{t(s.paused ? 'resume' : 'pause')}: {s.name}"
          >
            {#if s.paused}<Play size={18} fill="currentColor" />{:else}<Pause
                size={18}
                fill="currentColor"
              />{/if}
          </button>
          <button
            class="icon-btn"
            onclick={() => skip(s)}
            disabled={s.state !== 'playing'}
            title={t('skip')}
            aria-label="{t('skip')}: {s.name}"
          >
            <SkipForward size={18} fill="currentColor" />
          </button>
        {/if}
      </div>
    </li>
  {:else}
    <li class="panel col-span-full">
      <Empty text={t('overview.empty')}>
        {#if live.can('admin')}
          <button class="btn btn-primary" onclick={oncreate}>
            <Plus size={18} />{t('station.new')}
          </button>
        {/if}
      </Empty>
    </li>
  {/each}
</ul>

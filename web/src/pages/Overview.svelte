<script lang="ts">
  import { Headphones, Pause, Play, Plus, SkipForward, Square } from '@lucide/svelte'
  import { api, ok, type S } from '../lib/api'
  import { monitor } from '../lib/audio.svelte'
  import { clock } from '../lib/format'
  import { lang, t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Cover from '../ui/Cover.svelte'
  import Empty from '../ui/Empty.svelte'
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

<h1>{t('nav.overview')}</h1>
<ul class="grid gap-3">
  {#each live.list as s (s.id)}
    {const at = $derived(live.position(s.id))}
    <li class="panel relative overflow-hidden">
      <div class="flex flex-wrap items-center gap-x-4 gap-y-3 p-4 md:flex-nowrap">
        <div class="w-full md:w-44">
          <a href="/s/{s.id}" class="font-head text-xl font-semibold hover:underline">{s.name}</a>
          <div class="flex items-center gap-4">
            <StateDot station={s} text />
            <span class="num flex items-center gap-1 text-sm text-soft">
              <Headphones size={14} aria-hidden="true" />{s.listeners}
              <span class="sr-only">{t('listeners')}</span>
            </span>
          </div>
        </div>
        <div class="flex min-w-0 grow basis-60 items-center gap-3">
          <Cover src={s.now?.artwork} />
          <div class="min-w-0">
            <div class="truncate font-medium">{s.now?.title ?? '–'}</div>
            <div class="hint truncate">
              {s.now?.artist}
              {#if s.manual}<span class="tag ml-1">{s.manual.name}</span>{/if}
            </div>
          </div>
        </div>
        {#if s.now}
          <span class="num text-sm text-soft">{clock(at)} / {clock(s.now.duration)}</span>
        {/if}
        <div class="flex">
          <button
            class="icon-btn"
            onclick={() => monitor.toggleStation(s)}
            disabled={!s.enabled}
            title={t(monitor.station === s.id ? 'listen.stop' : 'listen.here')}
            aria-label="{t(monitor.station === s.id ? 'listen.stop' : 'listen.here')}: {s.name}"
          >
            {#if monitor.station === s.id}<Square size={20} />{:else}<Headphones size={20} />{/if}
          </button>
          {#if live.can('operator')}
            <button
              class="icon-btn"
              onclick={() => pause(s)}
              disabled={!s.enabled}
              title={t(s.paused ? 'resume' : 'pause')}
              aria-label="{t(s.paused ? 'resume' : 'pause')}: {s.name}"
            >
              {#if s.paused}<Play size={20} />{:else}<Pause size={20} />{/if}
            </button>
            <button
              class="icon-btn"
              onclick={() => skip(s)}
              disabled={s.state !== 'playing'}
              title={t('skip')}
              aria-label="{t('skip')}: {s.name}"
            >
              <SkipForward size={20} />
            </button>
          {/if}
        </div>
      </div>
      {#if s.now?.duration}
        <div
          class="absolute bottom-0 left-0 h-0.5 bg-accent"
          style:width="{(at / s.now.duration) * 100}%"
        ></div>
      {/if}
    </li>
  {:else}
    <li class="panel">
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
{#if live.library}
  <p class="hint">
    {t('library.summary', {
      tracks: live.library.tracks,
      hours: (live.library.seconds / 3600).toLocaleString(lang.code, { maximumFractionDigits: 1 }),
    })}
    {#if live.library.pending}
      {t('library.pending', { n: live.library.pending })}{/if}
  </p>
{/if}

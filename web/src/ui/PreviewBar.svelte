<script lang="ts">
  import { Headphones, LoaderCircle, RefreshCw, Square } from '@lucide/svelte'
  import type { S } from '../lib/api'
  import { monitor } from '../lib/audio.svelte'
  import { t } from '../lib/i18n.svelte'
  import { changedTransition } from '../lib/transition'

  let {
    upcoming,
    current,
    onrenew,
  }: {
    upcoming: S['UpcomingTrack'][]
    /** The track on air. */
    current?: number
    /** Listens to an entry of the queue instead. */
    onrenew: (index: number) => void
  } = $props()

  const changed = $derived(
    monitor.previewed && changedTransition(monitor.previewed.song, upcoming, current),
  )
</script>

{#if monitor.previewed}
  {const { song, from, stems } = $derived(monitor.previewed)}
  <section
    class="fixed inset-x-3 bottom-3 z-10 mx-auto flex max-w-xl flex-wrap items-center gap-x-3 gap-y-2 rounded-2xl bg-panel p-2 pl-4 shadow-float lg:left-[16.5rem]"
    aria-label={t('entry.preview', { title: song.title })}
  >
    <span class="text-accent" aria-hidden="true">
      {#if from === 'loading'}
        <LoaderCircle size={18} class="animate-spin" />
      {:else}
        <Headphones size={18} />
      {/if}
    </span>
    <span class="min-w-0 grow basis-40 text-sm">
      <span class="block truncate font-medium">{song.title}</span>
      <span class="block text-xs {changed ? 'text-warn' : 'text-soft'}" role="status">
        {#if changed}
          {t('entry.changed')}
        {:else if from === 'loading'}
          {t('entry.rendering')}
        {:else if from === 'browser'}
          {t('entry.browser')}
        {:else}
          {t(
            monitor.sound === 'air' ? 'entry.air_hint' : 'entry.mix_hint',
          )}{#if stems}{` · ${t('entry.stems_used')}`}{/if}
        {/if}
      </span>
    </span>
    {#if changed && changed.index >= 0}
      <button class="btn btn-quiet" onclick={() => onrenew(changed.index)}>
        <RefreshCw size={16} />{t('entry.renew')}
      </button>
    {/if}
    {#if from !== 'browser'}
      <span class="segments" role="group" aria-label={t('entry.compare')}>
        {#each ['air', 'mix'] as const as sound (sound)}
          <button
            type="button"
            aria-pressed={monitor.sound === sound}
            onclick={() => monitor.compare(sound)}
          >
            {t(`entry.${sound}`)}
          </button>
        {/each}
      </span>
    {/if}
    <button
      class="play-btn size-9"
      onclick={() => monitor.stopPreview()}
      aria-label={t('entry.stop')}
      title={t('entry.stop')}
    >
      <Square size={14} fill="currentColor" />
    </button>
  </section>
{/if}

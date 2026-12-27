<script lang="ts">
  import { RotateCw, X } from '@lucide/svelte'
  import { api, ok, type S } from '../../lib/api'
  import { dateTime, song, time } from '../../lib/format'
  import { t } from '../../lib/i18n.svelte'
  import { attempt } from '../../lib/toast.svelte'
  import Cover from '../../ui/Cover.svelte'

  let { download: d, done }: { download: S['Download']; done?: number } = $props()

  const over = $derived(!!d.finished_at)
  const params = $derived({ params: { path: { download: d.id } } })
  const cancel = () => attempt(() => ok(api.POST('/api/v1/downloads/{download}/cancel', params)))
  const retry = () => attempt(() => ok(api.POST('/api/v1/downloads/{download}/retry', params)))
</script>

<li class="flex flex-wrap items-center gap-x-3 gap-y-2 border-t border-line px-4 py-2">
  <Cover
    src={d.has_artwork ? `/api/v1/tracks/${d.track}/artwork` : null}
    seed={d.song.artist || d.song.title}
  />
  <div class="min-w-0 grow basis-40">
    <p class="truncate font-medium">{d.song.title || d.song.url}</p>
    <p class="hint truncate">{d.song.artist || '–'}</p>
    {#if d.error}
      <p class="text-sm {over ? 'text-bad' : 'text-soft'}">
        {t(`downloads.error.${d.error}`)}
        {#if !over && d.retry_at}{t('downloads.again_at', { time: time(d.retry_at) })}{/if}
      </p>
      {#if d.message}
        <details>
          <summary class="hint">{t('module.details')}</summary>
          <p class="hint break-words" lang="en">{d.message}</p>
        </details>
      {/if}
    {/if}
    {#if d.state === 'downloading'}
      <span class="mt-1.5 block h-1.5 overflow-hidden rounded-full bg-line" aria-hidden="true">
        <span class="block h-full bg-accent" style:width="{(done ?? 0) * 100}%"></span>
      </span>
    {/if}
  </div>
  <span class="tag {d.state === 'done' ? 'text-good!' : d.state === 'failed' ? 'text-bad!' : ''}">
    {t(`downloads.state.${d.state}`)}{d.state === 'downloading' && done != null
      ? ` ${Math.round(done * 100)} %`
      : ''}
  </span>
  {#if over}<span class="num hint">{dateTime(d.finished_at)}</span>{/if}
  {#if !over}
    <button
      class="icon-btn"
      onclick={cancel}
      title={t('cancel')}
      aria-label="{t('cancel')}: {song(d.song)}"
    >
      <X size={18} />
    </button>
  {:else if d.state === 'failed' || d.state === 'cancelled'}
    <button
      class="icon-btn"
      onclick={retry}
      title={t('downloads.retry')}
      aria-label="{t('downloads.retry')}: {song(d.song)}"
    >
      <RotateCw size={18} />
    </button>
  {/if}
</li>

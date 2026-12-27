<script lang="ts">
  import { api, ok, type S } from '../lib/api'
  import { clock, dateTime } from '../lib/format'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Empty from '../ui/Empty.svelte'
  import SplitState from './splits/SplitState.svelte'

  let list = $state.raw<S['SplitSummary'][] | null>(null)
  $effect(() => {
    void [live.splitsVersion, live.connections]
    attempt(async () => (list = (await ok(api.GET('/api/v1/splits'))).splits))
  })
</script>

<header>
  <h1>{t('splits')}</h1>
  <p class="hint">{t('splits.help')}</p>
</header>

{#if list}
  <section class="panel">
    <ul>
      {#each list as s (s.id)}
        <li class="not-first:border-t not-first:border-line">
          <a
            href="/splits/{s.id}"
            class="flex flex-wrap items-center gap-x-3 gap-y-1 px-4 py-2.5 hover:bg-ink/5"
          >
            <span class="min-w-0 grow basis-48">
              <span class="block truncate font-medium">{s.title}</span>
              <span class="hint block truncate">
                {s.artist || '–'} · {clock(s.duration)}
                {#if s.songs}· {t('downloads.songs', { n: s.songs })}{/if}
              </span>
              {#if s.error && s.state !== 'done'}
                <span class="block text-sm {s.state === 'failed' ? 'text-bad' : 'text-soft'}">
                  {t(`split.error.${s.error}`)}
                </span>
              {/if}
            </span>
            <SplitState split={s} />
            <span class="num hint">{dateTime(s.finished_at ?? s.created_at)}</span>
          </a>
        </li>
      {:else}
        <li><Empty text={t('splits.empty')} /></li>
      {/each}
    </ul>
  </section>
{/if}

<script lang="ts">
  import type { S } from '../lib/api'
  import { clock, song } from '../lib/format'
  import { has, t } from '../lib/i18n.svelte'
  let { queue }: { queue: Pick<S['DeepQueue'], 'jobs'> } = $props()
</script>

{#if queue.jobs.length}
  <div class="grid gap-2 {queue.jobs.length > 1 ? 'xl:grid-cols-2' : ''}">
    {#each queue.jobs as job (job.id)}
      {const phase = $derived(`deep.phase.${job.phase}`)}
      <div class="grid gap-2 rounded-lg border border-line bg-raised/50 p-3 text-sm">
        <div class="flex flex-wrap items-baseline gap-x-3 gap-y-1">
          <strong class="min-w-0 truncate" title={song(job.track)}>{song(job.track)}</strong>
          <span class="num ml-auto text-xs font-medium text-soft">
            #{job.id}
            {#if job.device}
              · {job.device.toUpperCase()}{/if}
            · {t('deep.job_threads', { n: job.threads })}
          </span>
        </div>
        <span class="truncate text-xs text-soft" title={job.track.path}>{job.track.path}</span>
        <progress max="100" value={job.percent} aria-label={song(job.track)}></progress>
        <div class="num flex flex-wrap items-baseline gap-x-3 gap-y-1 text-xs text-soft">
          <strong class="text-accent" title={t('deep.estimated')}>≈{job.percent}%</strong>
          <span class="font-medium text-ink">{has(phase) ? t(phase) : t('deep.now')}</span>
          <span class="sm:ml-auto">{t('deep.elapsed', { time: clock(job.elapsed) })}</span>
          {#if job.remaining != null}
            <span>{t('deep.remaining', { time: clock(job.remaining) })}</span>
          {/if}
        </div>
      </div>
    {/each}
  </div>
{/if}

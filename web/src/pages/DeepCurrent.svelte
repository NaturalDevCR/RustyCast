<script lang="ts">
  import type { S } from '../lib/api'
  import { song } from '../lib/format'
  import { t } from '../lib/i18n.svelte'
  let { queue }: { queue: Pick<S['DeepQueue'], 'running' | 'current'> } = $props()
</script>

{#if queue.running != null}
  <span class="flex min-w-0 flex-wrap items-baseline gap-x-2 gap-y-1">
    <span class="font-medium text-accent">{t('deep.running', { id: queue.running })}</span>
    {#if queue.current}
      <strong class="break-all text-ink">{song(queue.current)}</strong>
      <span class="break-all text-soft">{queue.current.path}</span>
    {/if}
  </span>
{/if}

<script lang="ts">
  import { TriangleAlert, X } from '@lucide/svelte'
  import { api, ok } from '../lib/api'
  import { serverText, t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { attempt } from '../lib/toast.svelte'

  const dismiss = (key: string) =>
    attempt(() => ok(api.DELETE('/api/v1/alerts/{key}', { params: { path: { key } } })))
</script>

{#if live.alerts.length}
  <ul class="grid gap-2">
    {#each live.alerts as a (a.key)}
      <li class="flex items-start gap-3 rounded-md bg-warn-soft py-1 pr-1 pl-4">
        <TriangleAlert size={18} class="mt-2.5 shrink-0 text-warn" aria-hidden="true" />
        <span class="grow py-2">
          <strong class="font-semibold">{t(`alert.${a.kind}`)}</strong>
          <span class="break-words text-soft">
            {a.kind === 'backup_failed' ? serverText(a.detail) : a.detail}
          </span>
          <span class="block text-sm">{t(`alert.${a.kind}.help`)}</span>
        </span>
        {#if live.can('operator')}
          <button class="icon-btn" aria-label={t('dismiss')} onclick={() => dismiss(a.key)}>
            <X size={18} />
          </button>
        {/if}
      </li>
    {/each}
  </ul>
{/if}

<script lang="ts">
  import { bytes } from '../lib/format'
  import { t } from '../lib/i18n.svelte'
  import { uploads } from '../lib/upload.svelte'

  const done = $derived(uploads.items.filter((i) => i.state === 'done').length)
  const failed = $derived(uploads.items.filter((i) => i.state === 'failed'))
  const active = $derived(uploads.items.filter((i) => i.state === 'sending'))
  const total = $derived(uploads.items.reduce((n, i) => n + i.file.size, 0))
  const sent = $derived(uploads.items.reduce((n, i) => n + i.sent, 0))
</script>

{#if uploads.items.length}
  <section class="panel grid gap-3 p-4" aria-label={t('upload')}>
    <div class="flex flex-wrap items-center gap-3">
      <h2 class="grow">{t('upload.progress', { done, total: uploads.items.length })}</h2>
      <span class="num hint">{bytes(sent)} / {bytes(total)}</span>
      {#if !uploads.busy}
        <button class="btn" onclick={() => uploads.clear()}>{t('close')}</button>
      {/if}
    </div>
    <progress class="h-2 w-full accent-accent" max={total || 1} value={sent}>{sent}</progress>
    {#if active.length}
      <ul class="hint">
        {#each active as i (i.id)}<li class="truncate">{i.file.name}</li>{/each}
      </ul>
    {/if}
    {#if failed.length}
      <ul class="grid gap-1">
        {#each failed as i (i.id)}
          <li class="flex items-center gap-3">
            <span class="min-w-0 grow">
              <span class="block truncate">{i.file.name}</span>
              <span class="hint text-bad!">{i.error}</span>
            </span>
            <button class="btn" onclick={() => uploads.retry(i)}>{t('retry')}</button>
          </li>
        {/each}
      </ul>
    {/if}
  </section>
{/if}

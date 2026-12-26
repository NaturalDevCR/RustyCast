<script lang="ts">
  import { Download, Plus, Trash2 } from '@lucide/svelte'
  import { api, ok, type S } from '../../lib/api'
  import { bytes, dateTime } from '../../lib/format'
  import { t } from '../../lib/i18n.svelte'
  import { attempt } from '../../lib/toast.svelte'
  import { ask } from '../../ui/ask.svelte'
  import Empty from '../../ui/Empty.svelte'

  let list = $state.raw<S['BackupInfo'][] | null>(null)
  let busy = $state(false)
  const load = () => attempt(async () => (list = await ok(api.GET('/api/v1/backups'))))
  load()

  async function create() {
    busy = true
    await attempt(async () => {
      await ok(api.POST('/api/v1/backups'))
      await load()
    }, t('backup.done'))
    busy = false
  }
  async function remove(name: string) {
    if (!(await ask(t('backup.delete_ask', { name }), t('delete')))) return
    await attempt(async () => {
      await ok(api.DELETE('/api/v1/backups/{name}', { params: { path: { name } } }))
      await load()
    })
  }
</script>

<div class="flex flex-wrap items-center justify-between gap-3">
  <p class="hint max-w-prose">{t('backups.help')}</p>
  <button class="btn btn-primary" onclick={create} disabled={busy}>
    <Plus size={18} />{t('backup.new')}
  </button>
</div>
<ul class="panel">
  {#each list ?? [] as b (b.name)}
    <li class="flex items-center gap-3 border-b border-line py-1 pr-2 pl-4 last:border-0">
      <span class="min-w-0 grow truncate">{b.name}</span>
      <span class="num hint max-sm:hidden">{dateTime(b.created_at)}</span>
      <span class="num hint">{bytes(b.size)}</span>
      <a
        class="icon-btn"
        href="/api/v1/backups/{b.name}"
        download
        aria-label="{t('download')}: {b.name}"
      >
        <Download size={18} />
      </a>
      <button class="icon-btn" aria-label="{t('delete')}: {b.name}" onclick={() => remove(b.name)}>
        <Trash2 size={18} />
      </button>
    </li>
  {:else}
    {#if list}<li><Empty text={t('backups.empty')} /></li>{/if}
  {/each}
</ul>

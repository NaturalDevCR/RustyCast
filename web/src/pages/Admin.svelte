<script lang="ts">
  import { untrack } from 'svelte'
  import { api, ok } from '../lib/api'
  import { t } from '../lib/i18n.svelte'
  import { live, newVersion } from '../lib/live.svelte'
  import { route } from '../lib/route.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Backups from './admin/Backups.svelte'
  import Audit from './admin/Audit.svelte'
  import Keys from './admin/Keys.svelte'
  import Migration from './admin/Migration.svelte'
  import Modules from './admin/Modules.svelte'
  import Server from './admin/Server.svelte'
  import System from './admin/System.svelte'
  import Users from './admin/Users.svelte'
  import Webhooks from './admin/Webhooks.svelte'

  const tabs = {
    system: System,
    users: Users,
    server: Server,
    modules: Modules,
    keys: Keys,
    webhooks: Webhooks,
    backups: Backups,
    migration: Migration,
    audit: Audit,
  }
  type Tab = keyof typeof tabs
  const tab = $derived((route.match('/admin/:tab')?.[0] ?? 'system') as Tab)
  const Page = $derived(tabs[tab])
  // Only where the tools are listed is there something to do about it.
  const updates = $derived(live.module?.state === 'ready' && live.module.tools.some(newVersion))

  // For the badge, and again after a reconnection, during which changes can be missed.
  $effect(() => {
    void live.connections
    untrack(() => attempt(() => live.takeModule(() => ok(api.GET('/api/v1/modules/downloader')))))
  })
</script>

<h1>{t('nav.admin')}</h1>
<nav class="tabs" aria-label={t('nav.admin')}>
  {#each Object.keys(tabs) as Tab[] as x (x)}
    <a href="/admin/{x}" aria-current={tab === x ? 'page' : undefined}>
      {t(`admin.${x}`)}
      {#if x === 'modules' && updates}
        <span class="tag bg-accent-soft text-ink" aria-hidden="true">1</span>
        <span class="sr-only">{t('module.badge')}</span>
      {/if}
    </a>
  {/each}
</nav>
{#if Page}<Page />{/if}

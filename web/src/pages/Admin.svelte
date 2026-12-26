<script lang="ts">
  import { t } from '../lib/i18n.svelte'
  import { route } from '../lib/route.svelte'
  import Backups from './admin/Backups.svelte'
  import Audit from './admin/Audit.svelte'
  import Keys from './admin/Keys.svelte'
  import Server from './admin/Server.svelte'
  import System from './admin/System.svelte'
  import Users from './admin/Users.svelte'
  import Webhooks from './admin/Webhooks.svelte'

  const tabs = {
    system: System,
    users: Users,
    server: Server,
    keys: Keys,
    webhooks: Webhooks,
    backups: Backups,
    audit: Audit,
  }
  type Tab = keyof typeof tabs
  const tab = $derived((route.match('/admin/:tab')?.[0] ?? 'system') as Tab)
  const Page = $derived(tabs[tab])
</script>

<h1>{t('nav.admin')}</h1>
<nav class="flex flex-wrap gap-1 border-b border-line pb-2" aria-label={t('nav.admin')}>
  {#each Object.keys(tabs) as Tab[] as x (x)}
    <a
      href="/admin/{x}"
      aria-current={tab === x ? 'page' : undefined}
      class="grid min-h-10 items-center rounded-md px-3 {tab === x
        ? 'bg-accent-soft font-medium'
        : 'text-soft hover:text-ink'}"
    >
      {t(`admin.${x}`)}
    </a>
  {/each}
</nav>
{#if Page}<Page />{/if}

<script lang="ts">
  import { t } from './lib/i18n.svelte'
  import { live } from './lib/live.svelte'
  import Login from './pages/Login.svelte'
  import Shell from './pages/Shell.svelte'
  import Overlays from './ui/Overlays.svelte'

  live.refresh()
</script>

{#if live.account}
  <Shell />
{:else if live.status}
  <Login />
{:else if live.unreachable}
  <p class="grid min-h-dvh place-items-center p-6 text-center" role="alert">{t('error.offline')}</p>
{/if}
<Overlays />

<script lang="ts">
  import { Scissors } from '@lucide/svelte'
  import { t } from '../../lib/i18n.svelte'
  import { live } from '../../lib/live.svelte'
</script>

<a class="btn" href="/splits">
  <Scissors size={18} />{t('splits.link')}
  {#if live.splitsWaiting}
    <span class="num tag" title={t('split.state.review')}>
      {live.splitsWaiting}<span class="sr-only"> {t('split.state.review')}</span>
    </span>
  {/if}
</a>

<script lang="ts">
  import { t } from '../lib/i18n.svelte'

  /** Appears at the bottom of a form that has changes. */
  let { changed, ondiscard }: { changed: boolean; ondiscard: () => void } = $props()
</script>

{#if changed}
  <div
    class="sticky bottom-3 z-10 flex flex-wrap items-center gap-2 rounded-lg border border-accent bg-raised py-2 pr-2 pl-4 shadow-lg"
  >
    <span class="grow">{t('unsaved')}</span>
    <button type="button" class="btn" onclick={ondiscard}>{t('discard')}</button>
    <button class="btn btn-primary">{t('save')}</button>
  </div>
{/if}

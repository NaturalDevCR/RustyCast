<script lang="ts">
  import { t } from '../lib/i18n.svelte'
  import { COLORS } from './state'

  let { color = $bindable() }: { color: string } = $props()
</script>

<fieldset class="grid gap-1">
  <legend class="label mb-1">{t('color')}</legend>
  <div class="flex flex-wrap gap-2">
    {#each COLORS as c, i (c)}
      <button
        type="button"
        class="size-9 rounded-md border-3 {color === c ? 'border-ink' : 'border-transparent'}"
        style:background={c}
        aria-pressed={color === c}
        aria-label="{t('color')} {i + 1}"
        onclick={() => (color = color === c ? '' : c)}
      ></button>
    {/each}
  </div>
</fieldset>

<script lang="ts">
  import { Palette } from '@lucide/svelte'
  import { COLORS } from '../lib/colors'
  import { t } from '../lib/i18n.svelte'

  /** Empty: a color that nothing else in the schedule has. */
  let { color = $bindable() }: { color: string } = $props()
  const own = $derived(!!color && !COLORS.includes(color))
</script>

<fieldset class="grid gap-1">
  <legend class="label mb-1">{t('color')}</legend>
  <div class="flex flex-wrap items-center gap-2">
    <button
      type="button"
      class="btn {color ? '' : 'border-ink!'}"
      aria-pressed={!color}
      onclick={() => (color = '')}
    >
      {t('color.auto')}
    </button>
    {#each COLORS as c, i (c)}
      <button
        type="button"
        class="size-9 rounded-md border-3 {color === c ? 'border-ink' : 'border-transparent'}"
        style:background={c}
        aria-pressed={color === c}
        aria-label="{t('color')} {i + 1}"
        onclick={() => (color = c)}
      ></button>
    {/each}
    <label
      class="relative grid size-9 cursor-pointer place-items-center rounded-md border-3 focus-within:outline-2 focus-within:outline-offset-2 focus-within:outline-accent {own
        ? 'border-ink text-white'
        : 'border-line text-soft'}"
      style:background={own ? color : null}
      title={t('color.own')}
    >
      <Palette size={18} aria-hidden="true" />
      <input
        type="color"
        class="absolute inset-0 cursor-pointer opacity-0"
        aria-label={t('color.own')}
        value={color || COLORS[0]}
        oninput={(e) => (color = e.currentTarget.value)}
      />
    </label>
  </div>
  {#if !color}<p class="hint">{t('color.auto_hint')}</p>{/if}
</fieldset>

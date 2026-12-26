<script lang="ts">
  import { Check, Copy } from '@lucide/svelte'
  import { t } from '../lib/i18n.svelte'

  let { value, label }: { value: string; label: string } = $props()
  let copied = $state(false)
  let field = $state<HTMLInputElement>()

  async function copy() {
    try {
      await navigator.clipboard.writeText(value)
    } catch {
      // The clipboard is only available with HTTPS.
      field?.select()
      document.execCommand('copy')
    }
    copied = true
    setTimeout(() => (copied = false), 1500)
  }
</script>

<div class="flex items-center gap-1">
  <input
    bind:this={field}
    class="input grow font-mono text-sm"
    readonly
    {value}
    aria-label={label}
    onfocus={(e) => e.currentTarget.select()}
  />
  <button class="icon-btn" onclick={copy} aria-label="{t('copy')}: {label}" title={t('copy')}>
    {#if copied}<Check size={18} />{:else}<Copy size={18} />{/if}
  </button>
</div>

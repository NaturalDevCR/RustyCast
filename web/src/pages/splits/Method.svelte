<script lang="ts">
  import { ScanSearch } from '@lucide/svelte'
  import { untrack } from 'svelte'
  import type { S } from '../../lib/api'
  import { t } from '../../lib/i18n.svelte'
  import MethodFields from './MethodFields.svelte'

  let {
    method: found,
    chapters,
    description,
    busy,
    onlook,
  }: {
    /** The one that found the parts. */
    method: S['SplitMethod']
    chapters: number
    description: string
    busy: boolean
    onlook: (method: S['SplitMethod']) => void
  } = $props()

  let method = $state(
    untrack(() =>
      found.kind === 'tracklist' ? { ...found, text: found.text ?? description } : found,
    ),
  )
  function look(e: SubmitEvent) {
    e.preventDefault()
    if (!busy) onlook($state.snapshot(method))
  }
</script>

<form class="grid gap-3" onsubmit={look}>
  <MethodFields bind:method {chapters} {description} />
  <button class="btn justify-self-start" aria-disabled={busy}>
    <ScanSearch size={18} />{t('split.look')}
  </button>
</form>

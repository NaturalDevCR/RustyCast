<script lang="ts">
  import type { S } from '../../lib/api'
  import { t } from '../../lib/i18n.svelte'

  let { split }: { split: S['SplitSummary'] } = $props()
  const color = $derived(
    { done: 'text-good!', failed: 'text-bad!', review: 'text-accent!' }[split.state as string],
  )
</script>

<span class="tag {color ?? ''}">
  {t(`split.state.${split.state}`)}{split.progress != null
    ? ` ${Math.round(split.progress * 100)} %`
    : ''}
</span>

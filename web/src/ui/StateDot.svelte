<script lang="ts">
  import type { S } from '../lib/api'
  import { stateText } from './state'

  let { station, text = false }: { station: S['StationStatus']; text?: boolean } = $props()
  const playing = $derived(station.state === 'playing')
  const trouble = $derived(station.state === 'idle')
</script>

<span
  class="inline-flex items-center gap-1.5 text-sm font-medium {playing
    ? 'text-good'
    : trouble
      ? 'text-warn'
      : 'text-soft'}"
  title={text ? undefined : stateText(station)}
>
  <span class="size-2 shrink-0 rounded-full bg-current" aria-hidden="true"></span>
  <span class={text ? '' : 'sr-only'}>{stateText(station)}</span>
</span>

<script lang="ts">
  import type { S } from '../lib/api'
  import { stateText } from './state'

  let { station, text = false }: { station: S['StationStatus']; text?: boolean } = $props()
  const playing = $derived(station.state === 'playing')
  const trouble = $derived(station.state === 'idle')
</script>

<span class="inline-flex items-center gap-2" title={text ? undefined : stateText(station)}>
  <span
    class="size-2.5 shrink-0 rounded-full border-2 {playing
      ? 'border-accent bg-accent'
      : trouble
        ? 'border-warn bg-warn'
        : 'border-soft'}"
    aria-hidden="true"
  ></span>
  <span class={text ? 'text-sm text-soft' : 'sr-only'}>{stateText(station)}</span>
</span>

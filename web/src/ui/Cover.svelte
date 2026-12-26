<script lang="ts">
  import { Music } from '@lucide/svelte'

  let { src, size = 'size-12' }: { src?: string | null; size?: string } = $props()
  let broken = $state<string | null>(null)
</script>

{#if src && broken !== src}
  <img
    {src}
    alt=""
    class="{size} shrink-0 rounded-md object-cover"
    onerror={() => (broken = src)}
  />
{:else}
  <span
    class="{size} grid shrink-0 place-items-center rounded-md border border-line bg-raised text-soft"
  >
    <Music size={20} aria-hidden="true" />
  </span>
{/if}

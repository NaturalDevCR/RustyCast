<script lang="ts">
  import type { Snippet } from 'svelte'
  import type { Design } from '../lib/page'
  import Ambient from '../ui/Ambient.svelte'

  /** The background that was chosen for the page, with everything else on it. */
  let {
    background: b,
    image,
    artwork,
    seed,
    children,
  }: {
    background: Design['background']
    image?: string | null
    artwork?: string | null
    seed: string
    children: Snippet
  } = $props()

  const paint = $derived(
    b.type === 'color'
      ? b.color
      : b.type === 'gradient'
        ? `linear-gradient(${b.angle}deg, ${b.from}, ${b.to})`
        : 'var(--bg)',
  )
</script>

{#if b.type === 'music'}
  <Ambient src={artwork} {seed} page class="rc-page min-h-dvh">{@render children()}</Ambient>
{:else}
  <div class="rc-page mixed min-h-dvh">
    <div class="rc-background fixed inset-0 -z-10 overflow-hidden" style:background={paint}>
      {#if b.type === 'image' && image}
        <div
          class="absolute bg-cover bg-center"
          style:inset="-{b.blur * 2}px"
          style:background-image="url({JSON.stringify(image)})"
          style:filter={b.blur ? `blur(${b.blur}px)` : undefined}
        ></div>
        <div class="absolute inset-0 bg-bg" style:opacity="{b.dim}%"></div>
      {/if}
    </div>
    {@render children()}
  </div>
{/if}

<style>
  /* Grays that fit any color behind them. */
  .mixed {
    --soft: color-mix(in oklab, var(--ink) 78%, transparent);
    --line: color-mix(in oklab, var(--ink) 20%, transparent);
    --panel: color-mix(in oklab, var(--bg) 55%, transparent);
    --raised: color-mix(in oklab, var(--ink) 10%, transparent);
  }
</style>

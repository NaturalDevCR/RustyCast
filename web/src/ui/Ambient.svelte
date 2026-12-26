<script lang="ts">
  import type { Snippet } from 'svelte'
  import { invented, tint } from '../lib/tint'

  /** An area lit by the colors of the music. */
  let {
    src,
    seed,
    children,
    page = false,
    class: extra = '',
  }: {
    src?: string | null
    seed: string
    children: Snippet
    page?: boolean
    class?: string
  } = $props()

  let color = $state('')
  $effect(() => {
    let current = true
    tint(src, seed).then((c) => current && (color = c))
    return () => (current = false)
  })
</script>

<div class={['ambient', extra, { page }]} style:--tint={color || invented(seed)}>
  {@render children()}
</div>

<style>
  @property --tint {
    syntax: '<color>';
    inherits: true;
    initial-value: transparent;
  }
  .ambient {
    background:
      radial-gradient(
        90% 140% at 0% 0%,
        color-mix(in oklab, var(--tint) 34%, transparent),
        transparent 75%
      ),
      linear-gradient(
        100deg,
        color-mix(in oklab, var(--tint) 16%, transparent),
        color-mix(in oklab, var(--tint) 5%, transparent)
      );
    transition: --tint 1.2s;
  }
  .page {
    background: linear-gradient(
      color-mix(in oklab, var(--tint) 42%, var(--bg)),
      color-mix(in oklab, var(--tint) 12%, var(--bg)) 34rem,
      var(--bg) 60rem
    );
  }
</style>

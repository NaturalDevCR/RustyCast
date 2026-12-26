<script lang="ts">
  import { ChevronRight, Folder, FolderOpen, Lock } from '@lucide/svelte'
  import { SvelteSet } from 'svelte/reactivity'
  import { untrack } from 'svelte'
  import type { Attachment } from 'svelte/attachments'
  import { t } from '../lib/i18n.svelte'
  import { leaf, trail, type Branch } from '../lib/tree'

  let {
    root,
    current,
    onpick,
    drop,
    drag,
    onmenu,
  }: {
    root: Branch
    current: string | null
    onpick: (path: string) => void
    /** Makes an element accept what is dragged onto a folder. */
    drop?: (path: string) => Attachment<HTMLElement>
    drag?: (path: string) => Attachment<HTMLElement>
    onmenu?: (e: MouseEvent, path: string) => void
  } = $props()

  const open = new SvelteSet<string>([''])
  $effect(() => {
    const folders = trail(current ?? '')
    untrack(() => folders.forEach((p) => open.add(p)))
  })
  const toggle = (path: string) => (open.has(path) ? open.delete(path) : open.add(path))

  function keys(e: KeyboardEvent, b: Branch) {
    const wants = { ArrowRight: true, ArrowLeft: false }[e.key]
    if (wants !== undefined && b.inside.length && open.has(b.path) !== wants) {
      e.preventDefault()
      toggle(b.path)
    }
  }
</script>

{#snippet branch(b: Branch, depth: number)}
  {const here = $derived(current === b.path)}
  {const Icon = $derived(here ? FolderOpen : Folder)}
  <li>
    <div
      class="group flex min-h-9 items-center rounded-lg text-sm data-over:bg-accent-soft data-over:outline-2 data-over:-outline-offset-2 data-over:outline-accent pointer-coarse:min-h-11 {here
        ? 'bg-ink/8 font-medium'
        : 'hover:bg-ink/5'}"
      style:padding-left="{depth * 0.9}rem"
      {@attach drop?.(b.path)}
      {@attach b.path ? drag?.(b.path) : undefined}
    >
      <button
        class="grid h-8 w-6 shrink-0 place-items-center text-soft {b.inside.length && depth
          ? ''
          : 'invisible'}"
        tabindex="-1"
        aria-label="{t('folder.toggle')}: {leaf(b.path)}"
        onclick={() => toggle(b.path)}
      >
        <ChevronRight size={14} class={open.has(b.path) ? 'rotate-90' : ''} />
      </button>
      <button
        class="flex min-w-0 grow items-center gap-2 self-stretch pr-2 text-left"
        aria-current={here ? 'true' : undefined}
        aria-expanded={b.inside.length ? open.has(b.path) : undefined}
        onclick={() => onpick(b.path)}
        ondblclick={() => b.path && toggle(b.path)}
        onkeydown={(e) => keys(e, b)}
        oncontextmenu={(e) => b.path && onmenu?.(e, b.path)}
      >
        <Icon size={16} class="shrink-0 {here ? 'text-accent' : 'text-soft'}" />
        <span class="grow truncate">{leaf(b.path) || t('library.root')}</span>
        {#if b.stations}<Lock size={12} class="shrink-0 text-soft" />{/if}
      </button>
    </div>
    {#if b.inside.length && open.has(b.path)}
      <ul>
        {#each b.inside as child (child.path)}{@render branch(child, depth + 1)}{/each}
      </ul>
    {/if}
  </li>
{/snippet}

<ul>{@render branch(root, 0)}</ul>

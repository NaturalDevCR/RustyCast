<script lang="ts" module>
  import type { Component } from 'svelte'

  export type Entry = {
    label: string
    icon: Component<{ size?: number }>
    bad?: boolean
    run: () => void
  }
</script>

<script lang="ts">
  let { x, y, entries, onclose }: { x: number; y: number; entries: Entry[]; onclose: () => void } =
    $props()

  /** On top of everything, and inside of the window. */
  function show(node: HTMLElement) {
    const before = document.activeElement as HTMLElement | null
    node.showPopover()
    const { width, height } = node.getBoundingClientRect()
    node.style.left = `${Math.max(8, Math.min(x, innerWidth - width - 8))}px`
    node.style.top = `${Math.max(8, Math.min(y, innerHeight - height - 8))}px`
    node.querySelector('button')?.focus({ preventScroll: true })
    return () => before?.isConnected && before.focus({ preventScroll: true })
  }
  function keys(e: KeyboardEvent & { currentTarget: HTMLElement }) {
    e.stopPropagation()
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key]
    if (e.key === 'Tab') onclose()
    if (!step) return
    e.preventDefault()
    const all = [...e.currentTarget.querySelectorAll('button')]
    const at = all.indexOf(document.activeElement as HTMLButtonElement)
    all.at((at + step) % all.length)?.focus()
  }
</script>

<div
  popover="auto"
  role="menu"
  tabindex="-1"
  {@attach show}
  ontoggle={(e) => e.newState === 'closed' && onclose()}
  onkeydown={keys}
  oncontextmenu={(e) => e.preventDefault()}
  class="fixed inset-auto m-0 min-w-52 rounded-xl border border-line bg-panel p-1 text-ink shadow-float"
>
  {#each entries as entry (entry.label)}
    <button
      role="menuitem"
      class="flex min-h-9 w-full items-center gap-3 rounded-lg px-3 text-left text-sm hover:bg-ink/8 focus-visible:bg-ink/8 focus-visible:outline-none pointer-coarse:min-h-11 {entry.bad
        ? 'text-bad'
        : ''}"
      onclick={() => {
        onclose()
        entry.run()
      }}
    >
      <entry.icon size={16} />{entry.label}
    </button>
  {/each}
</div>

<script lang="ts" module>
  /** Where something goes, seen from another one. */
  export type Place = 'first' | 'last' | { before: number } | { after: number }
</script>

<script lang="ts">
  import { ArrowDown, ArrowDownToLine, ArrowUp, ArrowUpToLine, GripVertical } from '@lucide/svelte'
  import { onDestroy } from 'svelte'
  import { t } from '../lib/i18n.svelte'
  import Menu, { type Entry } from './Menu.svelte'

  let {
    id,
    ids,
    label,
    onmove,
  }: {
    id: number
    /** Those that can be moved, in their order. Their elements have this number as `data-sort`. */
    ids: number[]
    label: string
    onmove: (to: Place) => void
  } = $props()

  let menu = $state.raw<{ x: number; y: number; entries: Entry[] } | null>(null)

  function open(button: HTMLElement) {
    const at = ids.indexOf(id)
    const [before, after] = [ids[at - 1], ids[at + 1]]
    const { left: x, bottom: y } = button.getBoundingClientRect()
    const up: Entry[] =
      before == null
        ? []
        : [
            { label: t('order.first'), icon: ArrowUpToLine, run: () => onmove('first') },
            { label: t('up'), icon: ArrowUp, run: () => onmove({ before }) },
          ]
    const down: Entry[] =
      after == null
        ? []
        : [
            { label: t('down'), icon: ArrowDown, run: () => onmove({ after }) },
            { label: t('order.last'), icon: ArrowDownToLine, run: () => onmove('last') },
          ]
    menu = { x, y, entries: [...up, ...down] }
  }

  /** Whether the last press moved something, and so is no click. */
  let dragged = false
  let stop: (() => void) | undefined
  onDestroy(() => stop?.())
  function press(e: PointerEvent & { currentTarget: HTMLElement }) {
    if (e.button || !e.isPrimary) return
    stop?.()
    dragged = false
    const button = e.currentTarget
    const item = button.closest<HTMLElement>('[data-sort]')!
    const pointer = e.pointerId
    const start = e.clientY + scrollY
    let y = e.clientY
    let target: { element: HTMLElement; to: Place } | null = null
    let frame = 0
    button.setPointerCapture(e.pointerId)

    const clear = () => target?.element.removeAttribute('data-drop')
    function follow() {
      if (!button.isConnected || !item.isConnected) return end()
      // Close to an edge, the page goes on.
      const edge = Math.min(80, innerHeight / 5)
      const by = y < edge ? y - edge : y > innerHeight - edge ? y - innerHeight + edge : 0
      if (by) scrollBy(0, by / 5)
      item.style.transform = `translateY(${y + scrollY - start}px)`
      clear()
      target = null
      for (const element of item.parentElement!.querySelectorAll<HTMLElement>(
        ':scope > [data-sort]',
      )) {
        const other = Number(element.dataset.sort)
        if (element === item || !ids.includes(other)) continue
        const box = element.getBoundingClientRect()
        if (y > box.top + box.height / 2) target = { element, to: { after: other } }
        else {
          target ??= { element, to: { before: other } }
          break
        }
      }
      target?.element.setAttribute(
        'data-drop',
        'after' in (target.to as object) ? 'after' : 'before',
      )
      frame = requestAnimationFrame(follow)
    }
    const move = (e: PointerEvent) => {
      y = e.clientY
      if (dragged || Math.abs(y + scrollY - start) < 6) return
      dragged = true
      item.classList.add('sorting')
      follow()
    }
    const end = (e?: PointerEvent) => {
      stop = undefined
      button.removeEventListener('pointermove', move)
      button.removeEventListener('pointerup', end)
      button.removeEventListener('pointercancel', end)
      button.removeEventListener('lostpointercapture', end)
      if (button.hasPointerCapture(pointer)) button.releasePointerCapture(pointer)
      cancelAnimationFrame(frame)
      clear()
      item.classList.remove('sorting')
      item.style.transform = ''
      if (
        e?.type !== 'pointerup' ||
        !dragged ||
        !target?.element.isConnected ||
        !button.isConnected ||
        !item.isConnected
      )
        return
      const at = ids.indexOf(id)
      const { to } = target as { to: { before?: number; after?: number } }
      // It is there already.
      if (to.after === ids[at - 1] && to.after != null) return
      if (to.before === ids[at + 1] && to.before != null) return
      onmove(to as Place)
    }
    stop = () => end()
    button.addEventListener('lostpointercapture', end)
    button.addEventListener('pointermove', move)
    button.addEventListener('pointerup', end)
    button.addEventListener('pointercancel', end)
  }
</script>

<button
  type="button"
  class="icon-btn cursor-grab touch-none"
  title={t('order')}
  aria-label="{t('order')}: {label}"
  aria-haspopup="menu"
  onpointerdown={press}
  onclick={(e) => (dragged ? (dragged = false) : open(e.currentTarget))}
>
  <GripVertical size={18} />
</button>
{#if menu}<Menu {...menu} onclose={() => (menu = null)} />{/if}

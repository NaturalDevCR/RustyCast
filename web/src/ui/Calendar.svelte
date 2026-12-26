<script lang="ts" module>
  import type { Block } from '../lib/week'

  export type Item = {
    key: string
    name: string
    color: string
    /** Takes turns with others instead of taking over. */
    soft: boolean
    note: string
    priority: number
    /** Why it is not heard. */
    warning?: string
  }
  export type Shown = Block & { id: string; item: Item; covered: { from: number; to: number }[] }
  export type Times = { from: number; to: number }
  export type Point = { x: number; y: number }
</script>

<script lang="ts">
  import { Layers2, TriangleAlert } from '@lucide/svelte'
  import { onMount } from 'svelte'
  import { t } from '../lib/i18n.svelte'
  import { clock, DAY, depths, lanes } from '../lib/week'

  /** Days next to each other with the hours from top to bottom. Blocks can be dragged. */
  let {
    days,
    list,
    lists,
    closed,
    now,
    edit,
    onopen,
    onlist,
    onadd,
    onplace,
    onassign,
  }: {
    days: { at: number; text: string; note: string; active: boolean; open?: () => void }[]
    list: Shown[]
    /** What can be dragged into the calendar, in groups. */
    lists: { name: string; items: Item[] }[]
    closed: Times[]
    now: number | null
    edit: boolean
    onopen: (block: Shown) => void
    onlist: (key: string) => void
    onadd: (key: string | null, times: Times) => Promise<void>
    onplace: (block: Shown, times: Times, copy: boolean, at: Point) => Promise<void>
    onassign: (block: Shown, key: string, at: Point) => Promise<void>
  } = $props()

  const HOUR = 46
  const SNAP = 15
  const y = (minute: number) => (minute / 60) * HOUR

  type Drag = {
    kind: 'move' | 'start' | 'end' | 'new' | 'list'
    block?: Shown
    item?: Item
    /** Minute at which the pointer took hold. */
    grab: number
    x: number
    y: number
    moved: boolean
    copy: boolean
    times: Times | null
    /** The playlist under the pointer. */
    over: string | null
    /** Dropped, but not stored yet. */
    done: boolean
  }
  let drag = $state.raw<Drag | null>(null)
  let scroller = $state<HTMLElement>()
  // A click follows every drag.
  let ignore = false
  let pointer = $state.raw<Point>({ x: 0, y: 0 })

  const at = (d: number, times: Times) => ({
    from: Math.max(times.from, d * DAY) - d * DAY,
    to: Math.min(times.to, (d + 1) * DAY) - d * DAY,
  })
  const touches = (d: number, b: Times) => b.to > d * DAY && b.from < (d + 1) * DAY
  const columns = $derived(
    days.map(({ at: d }) => ({
      d,
      parts: arrange(d),
      closed: closed.filter((c) => touches(d, c)).map((c) => at(d, c)),
    })),
  )
  /** What is heard lies on top. Only lists in rotation are next to each other. */
  function arrange(d: number) {
    const parts = list.filter((b) => touches(d, b)).map((block) => ({ block, ...at(d, block) }))
    const base = parts.filter((p) => p.block.item.soft)
    // Like the server: by priority, and then the one that started last. Empty ones are never heard.
    const strength = ({ block: b }: (typeof parts)[number]) =>
      b.item.warning ? -Infinity : b.item.priority * 100_000 + b.from
    const programs = parts
      .filter((p) => !p.block.item.soft)
      .sort((a, b) => (strength(a) === strength(b) ? 0 : strength(a) - strength(b)))
    const depth = depths(programs, base)
    const place = (part: (typeof parts)[number], left: string, width: string, z: number) => {
      // The name goes where the block can be seen.
      let label = part.from
      for (const c of part.block.covered) {
        const hidden = { from: c.from - d * DAY, to: c.to - d * DAY }
        if (hidden.from <= label && label < hidden.to) label = Math.min(hidden.to, part.to)
      }
      if (part.block.item.warning) label = part.from
      const named = label < part.to
      return { ...part, left, width, z, named, label: named ? label - part.from : 0 }
    }
    return [
      ...lanes(base).map((x) =>
        place(x.item, `${(x.lane / x.lanes) * 100}%`, `${100 / x.lanes}%`, 0),
      ),
      ...programs.map((p, i) => {
        const indent = `${Math.min(4, depth[i]!) * 0.8}rem`
        return place(p, indent, `calc(100% - ${indent})`, depth[i]! + 1)
      }),
    ]
  }
  const between = (b: Times) => `${clock(b.from)}–${clock(b.to)}`

  function minute(px: number, py: number): number | null {
    const column = document
      .elementsFromPoint(px, py)
      .find((e): e is HTMLElement => e instanceof HTMLElement && e.dataset.day !== undefined)
    if (!column) return null
    const box = column.getBoundingClientRect()
    const inside = Math.min(DAY - 1, Math.max(0, ((py - box.top) / box.height) * DAY))
    return Number(column.dataset.day) * DAY + inside
  }
  const snap = (m: number, step = SNAP) => Math.round(m / step) * step
  const limit = (m: number, a: number, b: number) => Math.min(b, Math.max(a, m))

  function begin(e: PointerEvent, kind: Drag['kind'], what: { block?: Shown; item?: Item }) {
    // Fingers scroll. They edit with the dialog.
    if (!edit || e.button !== 0 || e.pointerType === 'touch' || drag) return
    e.stopPropagation()
    e.preventDefault()
    const m = minute(e.clientX, e.clientY) ?? 0
    drag = {
      kind,
      ...what,
      grab: kind === 'new' ? Math.floor(m / 30) * 30 : m,
      x: e.clientX,
      y: e.clientY,
      moved: false,
      copy: false,
      times: null,
      over: null,
      done: false,
    }
  }
  function follow(e: PointerEvent) {
    if (!drag || drag.done) return
    pointer = { x: e.clientX, y: e.clientY }
    if (!drag.moved && Math.hypot(e.clientX - drag.x, e.clientY - drag.y) < 5) return
    if (scroller) {
      const box = scroller.getBoundingClientRect()
      if (e.clientY > box.bottom - 40) scroller.scrollTop += 14
      else if (e.clientY < box.top + 80) scroller.scrollTop -= 14
    }
    const { kind, block, grab } = drag
    const over =
      kind === 'move'
        ? (document.elementFromPoint(e.clientX, e.clientY)?.closest<HTMLElement>('[data-list]')
            ?.dataset.list ?? null)
        : null
    const m = minute(e.clientX, e.clientY)
    let times = drag.times
    if (kind === 'list') times = m === null ? null : { from: snap(m, 30), to: snap(m, 30) + 120 }
    else if (m !== null && kind === 'new') {
      const end = snap(m, 30)
      times = { from: Math.min(grab, end), to: Math.max(grab + 30, end) }
    } else if (m !== null && block) {
      if (kind === 'move') {
        const from = snap(block.from + m - grab)
        times = { from, to: from + block.to - block.from }
      } else if (kind === 'end') {
        times = { from: block.from, to: limit(snap(m), block.from + SNAP, block.from + DAY) }
      } else {
        times = { from: limit(snap(m), block.to - DAY, block.to - SNAP), to: block.to }
      }
    }
    const copy = e.altKey && kind === 'move'
    drag = { ...drag, moved: true, copy, over: over === block?.item.key ? null : over, times }
  }
  async function drop(e: PointerEvent) {
    const d = drag
    if (d?.done) return
    if (d && !d.moved) return (drag = null)
    if (d) ignore = true
    setTimeout(() => (ignore = false))
    if (!d) return
    drag = { ...d, done: true }
    const point = { x: e.clientX, y: e.clientY }
    const same = d.block && d.times?.from === d.block.from && d.times.to === d.block.to
    try {
      if (d.over) await onassign(d.block!, d.over, point)
      else if (!d.times || (same && !d.copy)) return
      else if (d.block) await onplace(d.block, d.times, d.copy, point)
      else await onadd(d.item?.key ?? null, d.times)
    } finally {
      drag = null
    }
  }
  const click = (act: () => void) => () => {
    if (!ignore) act()
  }
  function add(e: MouseEvent) {
    const m = minute(e.clientX, e.clientY)
    if (!edit || ignore || m === null) return
    const from = Math.floor(m / 30) * 30
    onadd(null, { from, to: from + 120 })
  }

  onMount(() => {
    // Begin with what matters: the present, or else the first block of the day.
    const starts = columns.flatMap((c) => c.parts.map((p) => p.from)).filter((m) => m >= 300)
    const first = now !== null ? (now % DAY) - 90 : Math.min(...starts, 480)
    scroller?.scrollTo({ top: y(first - 60) })
  })
</script>

<svelte:window
  onpointermove={follow}
  onpointerup={drop}
  onpointercancel={() => drag && !drag.done && (drag = null)}
  onkeydown={(e) => {
    if (e.key !== 'Escape' || !drag || drag.done) return
    drag = null
    ignore = true
  }}
/>

{#snippet face(item: Item, times: Times, height: number)}
  <span class="{height > 66 ? 'line-clamp-2' : 'truncate'} block shrink-0 font-semibold">
    {item.name}
  </span>
  {#if height > 34}<span class="num block truncate opacity-80">{between(times)}</span>{/if}
  {#if item.warning && height > 52}
    <span class="mt-0.5 flex items-center gap-1">
      <TriangleAlert size={12} class="shrink-0" /><span class="truncate">{item.warning}</span>
    </span>
  {/if}
{/snippet}

<div class="flex min-w-0 select-none {drag?.moved && !drag.done ? 'dragging' : ''}">
  <div bind:this={scroller} class="scroller min-w-0 grow">
    <div class="sticky top-0 z-20 flex border-b border-line bg-panel">
      <div class="hours shrink-0"></div>
      {#each days as day (day.at)}
        <svelte:element
          this={day.open ? 'button' : 'div'}
          role={day.open ? 'button' : undefined}
          onclick={day.open}
          class="flex min-w-0 flex-1 items-baseline justify-center gap-1.5 border-l border-line py-2.5 max-md:flex-col max-md:items-center max-md:gap-0 {day.open
            ? 'hover:bg-raised'
            : ''}"
        >
          <span class="truncate text-sm font-medium capitalize {day.active ? 'text-accent' : ''}">
            {day.text}
          </span>
          <span
            class="num text-sm {day.active
              ? 'rounded-full bg-accent px-1.5 font-semibold text-on-accent'
              : 'text-soft'}"
          >
            {day.note}
          </span>
        </svelte:element>
      {/each}
    </div>

    <div class="relative flex" style:height="{HOUR * 24}px" style:--hour="{HOUR}px">
      <div class="hours relative shrink-0" aria-hidden="true">
        {#each { length: 23 }, h (h)}
          <span
            class="num absolute right-2 -translate-y-1/2 text-xs text-soft"
            style:top="{y((h + 1) * 60)}px"
          >
            {clock((h + 1) * 60)}
          </span>
        {/each}
      </div>
      {#each columns as { d, parts, closed: shut }, c (d)}
        <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
        <div
          class="day {edit ? 'cursor-cell' : ''}"
          data-day={d}
          role="group"
          aria-label="{days[c]!.text} {days[c]!.note}"
          onpointerdown={(e) => begin(e, 'new', {})}
          onclick={(e) => e.target === e.currentTarget && add(e)}
        >
          {#each shut as s (s.from)}
            <div class="shut" style:top="{y(s.from)}px" style:height="{y(s.to - s.from)}px">
              {t('state.closed')}
            </div>
          {/each}
          {#each parts as part (part.block.id)}
            {const b = $derived(part.block)}
            {const height = $derived(y(part.to - part.from))}
            {const hidden = $derived(
              b.covered.length
                ? `. ${b.covered.map(between).join(', ')}: ${t('schedule.covered')}`
                : '',
            )}
            <button
              class="block-item {b.item.soft ? 'soft' : ''} {b.item.warning
                ? 'idle'
                : ''} {drag?.moved && drag.block?.id === b.id && !drag.copy ? 'ghosted' : ''}"
              style:--color={b.item.color}
              style:top="{y(part.from)}px"
              style:height="{height}px"
              style:left={part.left}
              style:width={part.width}
              style:z-index={part.z}
              style:padding-top="calc({y(part.label)}px + 0.2rem)"
              title="{b.item.name}, {between(b)}{hidden}"
              aria-label="{b.item.name}, {between(b)}{hidden}"
              onpointerdown={(e) => begin(e, 'move', { block: b })}
              onclick={click(() => onopen(b))}
              disabled={!edit}
            >
              {#if part.named}
                <!-- Stays in view while its block does. -->
                <span class="sticky top-13 block">
                  {@render face(b.item, b, y(part.to - part.from - part.label))}
                </span>
              {/if}
              {#if edit && part.from + d * DAY === b.from}
                <span
                  class="handle top-0"
                  aria-hidden="true"
                  onpointerdown={(e) => begin(e, 'start', { block: b })}
                ></span>
              {/if}
              {#if edit && part.to + d * DAY === b.to}
                <span
                  class="handle bottom-0"
                  aria-hidden="true"
                  onpointerdown={(e) => begin(e, 'end', { block: b })}
                ></span>
              {/if}
            </button>
          {/each}

          {#if drag?.moved && drag.times && !drag.over && touches(d, drag.times)}
            {const p = $derived(at(d, drag.times))}
            {const item = $derived(drag.block?.item ?? drag.item)}
            <div
              class="block-item draft"
              style:--color={item?.color ?? 'var(--accent)'}
              style:top="{y(p.from)}px"
              style:height="{y(p.to - p.from)}px"
            >
              {#if item}{@render face(item, drag.times, y(p.to - p.from))}
              {:else}<span class="num font-semibold">{between(drag.times)}</span>{/if}
            </div>
          {/if}
          {#if now !== null && now >= d * DAY && now < (d + 1) * DAY}
            <div class="now" style:top="{y(now - d * DAY)}px"></div>
          {/if}
        </div>
      {/each}
    </div>
  </div>

  {#if edit}
    <aside
      class="scroller w-60 shrink-0 border-l border-line p-3 max-lg:hidden"
      aria-label={t('nav.playlists')}
    >
      <p class="hint pb-2 text-xs!">{t('schedule.drag_hint')}</p>
      {#each lists as group (group.name)}
        <h2 class="pt-3 pb-1 text-xs! font-medium! text-soft">{group.name}</h2>
        {#each group.items as item (item.key)}
          <button
            class="list-item {drag?.over === item.key ? 'over' : ''}"
            style:--color={item.color}
            data-list={item.key}
            onpointerdown={(e) => begin(e, 'list', { item })}
            onclick={click(() => onlist(item.key))}
          >
            <span class="size-2.5 shrink-0 rounded-full bg-(--color)"></span>
            <span class="min-w-0 grow">
              <span class="block truncate text-sm font-medium">{item.name}</span>
              <span class="num block truncate text-xs text-soft">{item.note}</span>
            </span>
            {#if item.priority}
              <span class="tag num" title={t('priority')}>
                <Layers2 size={11} />{item.priority}
              </span>
            {/if}
          </button>
        {/each}
      {/each}
    </aside>
  {/if}
</div>

{#if drag?.moved && (drag.over || !drag.times)}
  {const item = $derived(drag.block?.item ?? drag.item)}
  {#if item}
    <!-- Held by the pointer while it is not over a day. -->
    <span
      class="num pointer-events-none fixed z-50 flex max-w-60 items-center gap-2 rounded-lg border border-line bg-panel px-3 py-1.5 text-sm font-medium shadow-float"
      style:left="{pointer.x + 14}px"
      style:top="{pointer.y + 14}px"
    >
      <span class="size-2.5 shrink-0 rounded-full" style:background={item.color}></span>
      <span class="truncate">{drag.block ? between(drag.block) : item.name}</span>
    </span>
  {/if}
{/if}

<style>
  .scroller {
    height: max(26rem, calc(100dvh - 19rem));
    overflow-y: auto;
    overscroll-behavior: contain;
  }
  .hours {
    width: 3.6rem;
  }
  .day {
    position: relative;
    flex: 1 1 0;
    min-width: 0;
    border-left: 1px solid var(--line);
    background-image: linear-gradient(var(--line) 1px, transparent 1px);
    background-size: 100% var(--hour);
    background-position: 0 -1px;
  }
  .shut {
    position: absolute;
    inset-inline: 0;
    padding: 0.25rem 0.5rem;
    font-size: 0.75rem;
    color: var(--soft);
    pointer-events: none;
    z-index: 8;
    background: repeating-linear-gradient(
      -45deg,
      color-mix(in oklab, var(--ink) 9%, transparent) 0 2px,
      transparent 2px 8px
    );
  }
  .block-item {
    position: absolute;
    overflow: clip;
    display: flex;
    flex-direction: column;
    justify-content: flex-start;
    min-height: 1.1rem;
    padding: 0.2rem 0.5rem;
    border-radius: 0.45rem;
    border: 1px solid var(--panel);
    font-size: 0.75rem;
    line-height: 1.3;
    text-align: left;
    color: var(--ink);
    background: color-mix(in oklab, var(--color) 52%, var(--panel));
    touch-action: pan-y;
    user-select: none;
  }
  .soft {
    background: color-mix(in oklab, var(--color) 24%, var(--panel));
  }
  .idle {
    border: 1px dashed var(--color);
    background: color-mix(in oklab, var(--color) 10%, var(--panel));
  }
  button.block-item:enabled {
    cursor: grab;
  }
  button.block-item:enabled:hover {
    background: color-mix(in oklab, var(--color) 62%, var(--panel));
  }
  button.soft:enabled:hover {
    background: color-mix(in oklab, var(--color) 34%, var(--panel));
  }
  .ghosted {
    opacity: 0.35;
  }
  .draft {
    inset-inline: 0;
    z-index: 10;
    pointer-events: none;
    background: color-mix(in oklab, var(--color) 72%, var(--panel));
    outline: 2px solid var(--color);
    box-shadow: 0 10px 30px -8px rgb(0 0 0 / 0.5);
  }
  .handle {
    position: absolute;
    inset-inline: 0;
    height: 7px;
    cursor: ns-resize;
  }
  .now {
    position: absolute;
    inset-inline: 0;
    z-index: 9;
    height: 2px;
    margin-top: -1px;
    background: var(--accent);
    pointer-events: none;
  }
  .now::before {
    content: '';
    position: absolute;
    left: -5px;
    top: -4px;
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: inherit;
  }
  .list-item {
    display: flex;
    width: 100%;
    align-items: center;
    gap: 0.6rem;
    padding: 0.4rem 0.6rem;
    margin-bottom: 0.25rem;
    border: 1px solid var(--line);
    border-radius: 0.55rem;
    text-align: left;
    cursor: grab;
    user-select: none;
  }
  .list-item:hover {
    background: var(--raised);
  }
  .over {
    border-color: var(--color);
    background: color-mix(in oklab, var(--color) 30%, var(--panel));
    outline: 2px solid var(--color);
  }
  .dragging,
  .dragging :global(*) {
    cursor: grabbing !important;
  }
</style>

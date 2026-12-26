<script lang="ts" module>
  export type Bar = {
    from: number
    to: number
    text: string
    title: string
    /** More than one if several playlists alternate. */
    colors: string[]
    look: 'plain' | 'strong' | 'closed' | 'empty'
    /** Minutes between two announcements, and the minute of the first one. */
    every?: { period: number; offset: number }
    /** Parts in which something else is heard. */
    covered?: { from: number; to: number }[]
    open?: () => void
  }
  export type Row = {
    key: string
    name: string
    note: string
    color?: string
    bars: Bar[]
    open?: () => void
    group?: string
    badge?: string
  }
</script>

<script lang="ts">
  import { Plus } from '@lucide/svelte'
  import { t } from '../lib/i18n.svelte'
  import { DAY } from '../lib/week'

  /** Lines with bars over a day or a week. Every item has its own line, so nothing overlaps. */
  let {
    rows,
    begin,
    length,
    now,
    heads,
    onadd,
  }: {
    rows: Row[]
    begin: number
    length: number
    now: number | null
    heads: { at: number; text: string; note?: string; active?: boolean; open?: () => void }[]
    onadd?: (from: number) => void
  } = $props()

  const week = $derived(length > DAY)
  const x = (minute: number) => ((minute - begin) / length) * 100
  const grid = $derived(week ? 100 / 7 : 100 / 12)

  const visible = (b: { from: number; to: number }) => b.to > begin && b.from < begin + length
  const left = (b: { from: number }) => Math.max(0, x(b.from))
  const width = (b: { from: number; to: number }) => Math.min(100, x(b.to)) - left(b)

  function fill(b: Bar): string {
    if (b.look === 'closed')
      return 'var(--stripes), color-mix(in oklab, var(--ink) 9%, var(--panel))'
    if (b.look === 'empty') return 'transparent'
    const strength = b.look === 'strong' ? 62 : 38
    const soft = b.colors.map((c) => `color-mix(in oklab, ${c} ${strength}%, var(--panel))`)
    return soft.length === 1 ? soft[0]! : `linear-gradient(90deg, ${soft.join(', ')})`
  }
  function edge(b: Bar): string {
    if (b.colors.length < 2) return b.colors[0] ?? 'transparent'
    const step = 100 / b.colors.length
    const stops = b.colors.map((c, i) => `${c} ${i * step}% ${(i + 1) * step}%`)
    return `linear-gradient(90deg, ${stops.join(', ')})`
  }
  /** Lines for announcements that come at certain times. */
  function marks(b: Bar): string | undefined {
    if (!b.every || week || b.every.period < 10) return undefined
    const from = Math.max(b.from, begin)
    const total = Math.min(b.to, begin + length) - from
    const first = (((b.every.offset - from) % b.every.period) + b.every.period) % b.every.period
    const lines: string[] = []
    for (let m = first; m < total; m += b.every.period) {
      const at = (m / total) * 100
      lines.push(`transparent ${at}%, ${b.colors[0]} ${at}% calc(${at}% + 2px), transparent 0`)
    }
    return `linear-gradient(90deg, ${lines.join(', ')})`
  }

  let ghost = $state<number | null>(null)
  const HOURS = 120
  function hour(e: { clientX: number; currentTarget: HTMLElement }) {
    const box = e.currentTarget.getBoundingClientRect()
    const minute = begin + ((e.clientX - box.left) / box.width) * length
    const snap = week ? 60 : 30
    return Math.min(begin + length - HOURS, Math.max(begin, Math.floor(minute / snap) * snap))
  }
  const two = (n: number) => String(n).padStart(2, '0')
  const clock = (m: number) => `${two(Math.floor((m % DAY) / 60))}:${two(m % 60)}`
</script>

<div class="lines" style:--grid="{grid}%">
  <div class="line sticky top-0 z-10 max-lg:top-[3.2rem]">
    <div class="name max-md:hidden!"></div>
    <div class="relative h-12 border-b border-line bg-panel max-md:h-11">
      {#each heads as head (head.at)}
        {#if head.open}
          <button
            class="absolute inset-y-0 flex flex-col items-start justify-center border-l border-line px-2 text-left text-sm leading-tight font-medium first:border-l-0 hover:bg-raised max-md:px-1 max-md:text-xs {head.active
              ? 'text-accent'
              : ''}"
            style:left="{x(head.at)}%"
            style:width="{grid}%"
            onclick={head.open}
          >
            <span class="capitalize">{head.text}</span>
            <span class="num text-xs font-normal text-soft">{head.note}</span>
          </button>
        {:else}
          <span
            class="num absolute bottom-1.5 text-xs text-soft {head.at === begin
              ? ''
              : '-translate-x-1/2'} max-md:[&:nth-child(3n-1)]:hidden max-md:[&:nth-child(3n)]:hidden"
            style:left="{x(head.at)}%"
          >
            {head.text}
          </span>
        {/if}
      {/each}
      {#if now !== null}
        <span class="now-dot" style:left="{x(now)}%"></span>
      {/if}
    </div>
  </div>

  {#each rows as row (row.key)}
    {#if row.group}
      <h2 class="group-name">{row.group}</h2>
    {/if}
    <div class="line" role="group" aria-label={row.name}>
      <svelte:element
        this={row.open ? 'button' : 'div'}
        class="name {row.open ? 'hover:bg-raised' : ''}"
        onclick={row.open}
        role={row.open ? 'button' : undefined}
      >
        {#if row.color}
          <span class="size-2.5 shrink-0 rounded-full" style:background={row.color}></span>
        {/if}
        <span class="min-w-0 grow">
          <span class="block truncate text-sm font-medium">{row.name}</span>
          <span class="num block truncate text-xs text-soft">{row.note}</span>
        </span>
        {#if row.badge}<span class="tag num">{row.badge}</span>{/if}
      </svelte:element>
      <div class="track">
        {#each row.bars.filter(visible) as b, i (i)}
          <svelte:element
            this={b.open ? 'button' : 'div'}
            class="bar {b.look}"
            title={b.title}
            aria-label={b.title}
            role={b.open ? 'button' : 'img'}
            onclick={b.open}
            style:left="{left(b)}%"
            style:width="{width(b)}%"
            style:background={fill(b)}
          >
            {#if marks(b)}<span class="absolute inset-0" style:background={marks(b)}></span>{/if}
            {#if b.look === 'plain' || b.look === 'strong'}
              <span class="edge" style:background={edge(b)}></span>
            {/if}
            {#each (b.covered ?? []).filter(visible) as c (c.from)}
              <span
                class="covered"
                style:left="{((left(c) - left(b)) / width(b)) * 100}%"
                style:width="{(width(c) / width(b)) * 100}%"
              ></span>
            {/each}
            {#if !week && !b.every && width(b) > 5}
              <span class="num text">{b.text}</span>
            {/if}
          </svelte:element>
        {/each}
        {#if now !== null}<span class="now" style:left="{x(now)}%"></span>{/if}
      </div>
    </div>
  {/each}

  {#if onadd}
    <div class="line">
      <div class="name text-soft"><Plus size={16} />{t('schedule.new')}</div>
      <button
        class="track cursor-copy text-left"
        aria-label={t('schedule.add_here')}
        onpointermove={(e) => (ghost = hour(e))}
        onpointerleave={() => (ghost = null)}
        onclick={(e) => onadd(e.detail ? hour(e) : begin + 480)}
      >
        {#if ghost === null}
          <span class="hint pointer-events-none absolute inset-0 grid place-items-center text-xs!">
            {t('schedule.add_here')}
          </span>
        {:else}
          <span
            class="bar pointer-events-none grid place-items-center border border-dashed border-accent bg-accent-soft"
            style:left="{x(ghost)}%"
            style:width="{(HOURS / length) * 100}%"
          >
            {#if !week}<span class="num text-xs font-medium">{clock(ghost)}</span>{/if}
          </span>
        {/if}
      </button>
    </div>
  {/if}
</div>

<style>
  .lines {
    --stripes: repeating-linear-gradient(
      -45deg,
      color-mix(in oklab, var(--ink) 13%, transparent) 0 2px,
      transparent 2px 7px
    );
  }
  .line {
    display: grid;
    grid-template-columns: 16.5rem minmax(0, 1fr);
  }
  .name {
    display: flex;
    align-items: center;
    gap: 0.65rem;
    min-width: 0;
    padding: 0.3rem 0.75rem 0.3rem 1rem;
    text-align: left;
    border-right: 1px solid var(--line);
    font-size: 0.875rem;
  }
  .group-name {
    padding: 0.9rem 1rem 0.35rem;
    font-size: 0.75rem;
    font-weight: 500;
    letter-spacing: 0;
    color: var(--soft);
    border-top: 1px solid var(--line);
  }
  .track {
    position: relative;
    width: 100%;
    min-height: 2.75rem;
    background-image: linear-gradient(90deg, var(--line) 1px, transparent 1px);
    background-size: var(--grid) 100%;
  }
  .bar {
    position: absolute;
    top: 0.3rem;
    bottom: 0.3rem;
    min-width: 4px;
    overflow: hidden;
    border-radius: 0.4rem;
    text-align: left;
    border: 1px solid var(--panel);
    background-clip: padding-box !important;
  }
  button.bar:hover {
    filter: brightness(0.96) saturate(1.3);
  }
  :global([data-theme='dark']) button.bar:hover {
    filter: brightness(1.2);
  }
  .strong {
    top: 0.15rem;
    bottom: 0.15rem;
  }
  .empty {
    border: 1px dashed var(--line);
  }
  .edge {
    position: absolute;
    inset: 0 0 auto;
    height: 3px;
  }
  .plain .edge {
    inset: 0 auto 0 0;
    width: 3px;
    height: auto;
  }
  .covered {
    position: absolute;
    inset-block: 0;
    background: var(--stripes), color-mix(in oklab, var(--panel) 78%, transparent);
  }
  .text {
    position: absolute;
    inset: 0;
    display: block;
    overflow: hidden;
    padding: 0 0.6rem;
    font-size: 0.8125rem;
    font-weight: 500;
    line-height: 2.1rem;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .strong .text {
    line-height: 2.45rem;
    font-weight: 600;
  }
  .now {
    position: absolute;
    inset-block: 0;
    width: 2px;
    margin-left: -1px;
    background: var(--accent);
    pointer-events: none;
  }
  .now-dot {
    position: absolute;
    bottom: -5px;
    width: 10px;
    height: 10px;
    margin-left: -5px;
    border-radius: 50%;
    background: var(--accent);
    pointer-events: none;
  }
  @media (max-width: 47.99rem) {
    .line {
      grid-template-columns: minmax(0, 1fr);
    }
    .name {
      padding: 0.55rem 0.75rem 0;
      border-right: 0;
    }
    .plain .text {
      display: none;
    }
  }
</style>

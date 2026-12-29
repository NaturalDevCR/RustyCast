<script lang="ts">
  import type { S } from '../lib/api'
  import { time } from '../lib/format'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { invented } from '../lib/tint'
  import { outline, wave, type Wave } from './waves'

  /** The program as a strip that moves past the present moment. */
  let {
    station,
    upcoming,
    timeZone,
  }: { station: S['StationStatus']; upcoming: S['UpcomingTrack'][]; timeZone?: string } = $props()

  let width = $state(1000)
  const seconds = $derived(Math.max(240, width * 0.55))
  const HEAD = 0.14
  const now = $derived(live.now / 1000)
  const position = $derived(live.position(station.id))
  const left = (at: number) => (HEAD + (at - now) / seconds) * 100

  type Block = {
    key: string
    track: number
    title: string
    artist: string
    at: number
    cue_in: number
    length: number
    jingle: boolean
    asked: boolean
    current: boolean
  }

  const blocks = $derived.by(() => {
    const list: Block[] = []
    const next = upcoming[0]
    const playing = station.now
    if (playing) {
      const begin = now - position + playing.cue_in
      const end = next ? next.at : now - position + (playing.duration ?? 0)
      list.push({
        key: `now-${playing.history}`,
        track: playing.track,
        title: playing.title,
        artist: playing.artist,
        at: begin,
        cue_in: playing.cue_in,
        length: Math.max(1, end - begin),
        jingle: playing.jingle,
        asked: playing.source.type === 'request',
        current: true,
      })
    }
    for (const [i, u] of upcoming.entries()) {
      if (left(u.at) > 100) break
      list.push({
        key: `${u.at}-${u.track}-${i}`,
        track: u.track,
        title: u.title,
        artist: u.artist,
        at: u.at,
        cue_in: u.cue_in,
        length: u.seconds,
        jingle: u.jingle,
        asked: u.source.type === 'request',
        current: false,
      })
    }
    return list
  })

  let waves = $state.raw<Record<number, Wave>>({})
  const wanted = $derived([...new Set(blocks.map((b) => b.track))].join())
  $effect(() => {
    for (const id of wanted.split(',').filter(Boolean).map(Number)) {
      wave(id).then((w) => {
        if (w) waves = { ...waves, [id]: w }
      })
    }
  })

  function shape(b: Block): string {
    const w = waves[b.track]
    const length = w?.track.duration
    if (!w || !length) return ''
    const from = b.cue_in / length
    return outline(w.points, from, from + b.length / length, 160)
  }

  /** Keeps the title readable: inside the strip and beside the line, not under it. */
  function indent(b: Block): number {
    const start = (left(b.at) / 100) * width
    const visible = Math.max(8, 8 - start)
    const line = HEAD * width - start
    const rest = (b.length / seconds) * width - line
    return b.current && (rest > 110 || rest > line) ? line + 10 : visible
  }

  const step = $derived(seconds > 500 ? 120 : 60)
  const ticks = $derived.by(() => {
    const first = Math.ceil((now - seconds * HEAD) / step) * step
    return Array.from({ length: Math.ceil(seconds / step) }, (_, i) => first + i * step)
  })
</script>

<div
  class="relative h-36 overflow-hidden border-t border-line bg-bg/50 select-none"
  bind:clientWidth={width}
  role="img"
  aria-label={t('strip.label')}
>
  {#each ticks as tick (tick)}
    <span
      class="num absolute top-0 border-l border-line pt-1.5 pl-1.5 text-[0.6875rem] leading-none text-soft"
      style:left="{left(tick)}%"
    >
      {time(tick, timeZone)}
    </span>
  {/each}
  {#each blocks as b (b.key)}
    {const played = $derived(b.current ? ((now - b.at) / b.length) * 100 : 0)}
    {const path = $derived(shape(b))}
    {const color = $derived(invented(b.artist || b.title))}
    <div
      class="absolute top-6 bottom-3 overflow-hidden rounded-lg"
      style:background="color-mix(in oklab, {color}
      {b.current ? 24 : 13}%, var(--panel))"
      style:left="{left(b.at)}%"
      style:width="calc({(b.length / seconds) * 100}% - 2px)"
    >
      <svg
        viewBox="0 0 160 100"
        preserveAspectRatio="none"
        class="absolute inset-x-0 top-10 bottom-1.5 h-[calc(100%-2.9rem)] w-full"
        aria-hidden="true"
      >
        <path d={path} fill={color} opacity={b.current ? 0.45 : 0.75} />
        {#if b.current}
          <path d={path} fill={color} style:clip-path="inset(0 {Math.max(0, 100 - played)}% 0 0)" />
        {/if}
      </svg>
      <div class="relative py-1 pr-2 whitespace-nowrap" style:padding-left="{indent(b)}px">
        <div class="truncate text-sm leading-tight font-semibold">
          {b.title}
          {#if b.asked}<span class="tag ml-1">{t('source.request')}</span>{/if}
        </div>
        <div class="truncate text-xs text-soft">{b.artist || (b.jingle ? t('jingle') : ' ')}</div>
      </div>
    </div>
  {/each}
  {#if !blocks.length}
    <p class="absolute inset-0 grid place-items-center px-4 pt-6 text-center text-soft">
      {t(station.enabled ? 'strip.empty' : 'state.stopped')}
    </p>
  {/if}
  <div
    class="absolute top-0 bottom-0 w-0.5 rounded-full {station.state === 'playing'
      ? 'bg-accent'
      : 'bg-soft'}"
    style:left="{HEAD * 100}%"
    aria-hidden="true"
  ></div>
</div>

<script lang="ts">
  import { ZoomIn, ZoomOut } from '@lucide/svelte'
  import { end, heights, move, writeTime, type Part } from '../../lib/cuts'
  import { t } from '../../lib/i18n.svelte'
  import { outline } from '../../ui/waves'

  let {
    split,
    duration,
    position,
    disabled,
    parts = $bindable(),
    onplay,
    onjoin,
  }: {
    split: number
    /** Of the recording, in seconds. */
    duration: number
    /** What is heard right now. */
    position: number
    disabled: boolean
    parts: Part[]
    onplay: (at: number) => void
    onjoin: (part: number) => void
  } = $props()

  const MOST_ZOOM = 64
  let points = $state.raw(new Uint8Array())
  $effect(() => {
    fetch(`/api/v1/splits/${split}/levels`)
      .then(async (answer) => {
        if (answer.ok) points = heights(new Uint8Array(await answer.arrayBuffer()))
      })
      .catch(() => {})
  })

  let zoom = $state(1)
  let width = $state(0)
  let view = $state<HTMLDivElement>()
  let box = $state<HTMLDivElement>()
  let dragging = $state<number | null>(null)
  /** Letting go of a cut is a click as well, but not one to listen. */
  let grabbed = false
  /** One bar every three pixels. */
  const bars = $derived(Math.max(100, Math.min(points.length, Math.round((width * zoom) / 3))))
  const shape = $derived(outline(points, 0, 1, bars))

  /** Keeps what is in the middle there. */
  function enlarge(by: number) {
    const next = Math.min(MOST_ZOOM, Math.max(1, zoom * by))
    const node = view
    if (!node || next === zoom) return
    const middle = (node.scrollLeft + node.clientWidth / 2) / zoom
    zoom = next
    requestAnimationFrame(() => (node.scrollLeft = middle * next - node.clientWidth / 2))
  }
  const at = (e: MouseEvent) => {
    const r = box!.getBoundingClientRect()
    return Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)) * duration
  }
  const place = (seconds: number) => `${(seconds / duration) * 100}%`

  function press(e: KeyboardEvent, i: number) {
    const by = { ArrowLeft: -0.1, ArrowRight: 0.1 }[e.key]
    if (by) parts = move(parts, i, parts[i]!.start + by * (e.shiftKey ? 10 : 1), duration)
    else if (e.key === 'Delete' || e.key === 'Backspace') onjoin(i - 1)
    else if (e.key === 'Enter' || e.key === ' ') onplay(parts[i]!.start - 5)
    else return
    e.preventDefault()
  }
</script>

<div class="grid gap-2">
  <div class="flex items-center gap-1">
    <p class="hint grow">{t('split.cuts.help')}</p>
    <button
      class="icon-btn"
      disabled={zoom === 1}
      aria-label={t('split.zoom_out')}
      title={t('split.zoom_out')}
      onclick={() => enlarge(0.5)}
    >
      <ZoomOut size={18} />
    </button>
    <button
      class="icon-btn"
      disabled={zoom === MOST_ZOOM}
      aria-label={t('split.zoom_in')}
      title={t('split.zoom_in')}
      onclick={() => enlarge(2)}
    >
      <ZoomIn size={18} />
    </button>
  </div>
  <div
    bind:this={view}
    bind:clientWidth={width}
    class="overflow-x-auto rounded-md border border-line bg-raised"
  >
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div
      bind:this={box}
      class="relative mb-6 h-32"
      style:width="{zoom * 100}%"
      onpointerdown={(e) => (grabbed = e.target !== e.currentTarget)}
      onclick={(e) => !grabbed && onplay(at(e))}
      onpointermove={(e) => {
        if (dragging != null) parts = move(parts, dragging, at(e), duration)
      }}
      onpointerup={() => (dragging = null)}
      onpointercancel={() => (dragging = null)}
    >
      {#each parts as part, i (i)}
        {#if !part.selected}
          <div
            class="pointer-events-none absolute inset-y-0 bg-ink/8"
            style:left={place(part.start)}
            style:width={place(end(parts, i, duration) - part.start)}
          ></div>
        {/if}
      {/each}
      <svg
        viewBox="0 0 {bars} 100"
        preserveAspectRatio="none"
        class="pointer-events-none absolute inset-0 h-full w-full"
        aria-hidden="true"
      >
        <path d={shape} fill="var(--soft)" opacity=".7" />
      </svg>
      {#if position}
        <div
          class="pointer-events-none absolute inset-y-0 w-px bg-ink"
          style:left={place(position)}
        ></div>
      {/if}
      {#each parts as part, i (i)}
        {#if i}
          <button
            type="button"
            role="slider"
            aria-label="{t('split.cut', { n: i })}: {part.title}"
            aria-valuemin={0}
            aria-valuemax={duration}
            aria-valuenow={part.start}
            aria-valuetext={writeTime(part.start)}
            {disabled}
            class="absolute top-0 -bottom-6 w-6 -translate-x-1/2 cursor-ew-resize touch-none disabled:cursor-default"
            style:left={place(part.start)}
            onpointerdown={(e) => {
              dragging = i
              box?.setPointerCapture(e.pointerId)
            }}
            onkeydown={(e) => press(e, i)}
          >
            <span class="absolute inset-y-0 left-1/2 w-0.5 -translate-x-1/2 bg-accent"></span>
            <span
              class="num absolute bottom-0 left-1/2 grid h-5 min-w-5 -translate-x-1/2 place-items-center rounded bg-accent px-1 text-xs font-semibold text-on-accent"
            >
              {i}
            </span>
          </button>
        {/if}
      {/each}
    </div>
  </div>
</div>

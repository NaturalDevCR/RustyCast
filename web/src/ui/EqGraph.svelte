<script lang="ts">
  import type { S } from '../lib/api'
  import { onDestroy } from 'svelte'
  import { bandDb, place } from '../lib/eq'
  import { t } from '../lib/i18n.svelte'

  let {
    eq,
    highPass,
    selected = $bindable(),
    disabled,
    onchange,
    spectrum,
    change,
  }: {
    eq: { enabled: boolean; bands: S['EqBand'][] }
    highPass: { enabled: boolean; freq: number }
    selected: number
    disabled: boolean
    onchange: () => void
    spectrum: S['Spectrum'] | null
    /** What the dynamics add to the gain of every band. */
    change: number[] | undefined
  } = $props()

  const W = 1000
  const H = 320
  const RANGE = 18
  const MIN = 20
  const MAX = 20_000
  const x = (hz: number) => place(hz) * W
  const y = (db: number) => H / 2 - (db / RANGE) * (H / 2)
  const hz = (px: number) => MIN * Math.pow(MAX / MIN, px / W)
  const clamp = (v: number, a: number, b: number) => Math.min(b, Math.max(a, v))

  const points = Array.from({ length: 201 }, (_, i) => hz((i / 200) * W))
  const path = (f: (hz: number) => number) =>
    points
      .map((p, i) => `${i ? 'L' : 'M'}${x(p).toFixed(1)} ${y(clamp(f(p), -40, 40)).toFixed(1)}`)
      .join('')
  // Second-order high-pass (Butterworth).
  const cut = (p: number) =>
    highPass.enabled ? -10 * Math.log10(1 + Math.pow(highPass.freq / p, 4)) : 0
  const sum = (bands: S['EqBand'][]) => (p: number) =>
    cut(p) + (eq.enabled ? bands.reduce((sum, b) => sum + bandDb(b, p), 0) : 0)
  const total = $derived(path(sum(eq.bands)))
  const moves = (b: S['EqBand'] | undefined): b is S['EqBand'] & { dynamic: S['EqDynamics'] } =>
    !!b?.enabled && !!b.dynamic?.enabled && b.kind !== 'notch'
  const moved = (b: S['EqBand'], db: number) => ({ ...b, gain_db: b.gain_db + db })

  // ----- What happens at the moment, drawn smoothly between the messages of the server
  let now = $state.raw<number[]>([])
  const moving = $derived(eq.enabled && eq.bands.some(moves))
  const actual = $derived(
    moving ? path(sum(eq.bands.map((b, i) => (moves(b) ? moved(b, now[i] ?? 0) : b)))) : '',
  )
  /** Everything between the gain and the end of the range. */
  const reach = $derived.by(() => {
    const b = eq.bands[selected]
    if (!moves(b)) return ''
    const end = moved(b, b.dynamic.range_db ?? 0)
    const back = [...points].reverse()
    return `${path((p) => bandDb(b, p))}${back
      .map((p) => `L${x(p).toFixed(1)} ${y(bandDb(end, p)).toFixed(1)}`)
      .join('')}Z`
  })

  let canvas = $state<HTMLCanvasElement>()
  /** The bottom of the graph. The top is 0 dB. */
  const FLOOR = -84
  const shown: Record<'input' | 'output', number[]> = { input: [], output: [] }
  let last = 0
  let frame = requestAnimationFrame(function draw(at) {
    frame = requestAnimationFrame(draw)
    // Thirty times per second are enough.
    if (at - last < 30) return
    const secs = Math.min(0.2, (at - last) / 1000)
    last = at
    if (moving) {
      const k = 1 - Math.exp(-secs / 0.05)
      now = eq.bands.map((_, i) => (now[i] ?? 0) + k * ((change?.[i] ?? 0) - (now[i] ?? 0)))
    }
    const g = canvas?.getContext('2d')
    if (!canvas || !g) return
    const scale = devicePixelRatio || 1
    const [w, h] = [canvas.clientWidth * scale, canvas.clientHeight * scale]
    if (canvas.width !== Math.round(w) || canvas.height !== Math.round(h))
      [canvas.width, canvas.height] = [w, h]
    g.clearRect(0, 0, w, h)
    if (!spectrum) return
    const style = getComputedStyle(canvas)
    for (const name of ['output', 'input'] as const) {
      // Rises quickly and falls slowly, so that the eye can follow.
      const levels = spectrum[name].map((db, i) => {
        const old = shown[name][i] ?? FLOOR
        return old + (1 - Math.exp(-secs / (db > old ? 0.03 : 0.25))) * (db - old)
      })
      shown[name] = levels
      g.beginPath()
      levels.forEach((db, i) =>
        g.lineTo((i / (levels.length - 1)) * w, Math.min(1.01, db / FLOOR) * h),
      )
      if (name === 'output') {
        g.lineTo(w, h * 1.01)
        g.lineTo(0, h * 1.01)
        g.fillStyle = style.getPropertyValue('--ink')
        g.globalAlpha = 0.13
        g.fill()
      } else {
        g.strokeStyle = style.getPropertyValue('--soft')
        g.lineWidth = scale
        g.globalAlpha = 0.7
        g.stroke()
      }
      g.globalAlpha = 1
    }
  })
  onDestroy(() => cancelAnimationFrame(frame))
  const band = $derived(eq.bands[selected] ? path((p) => bandDb(eq.bands[selected]!, p)) : '')

  let svg = $state<SVGSVGElement>()
  let dragging = $state<'' | 'gain' | 'range'>('')
  let width = $state(W)
  let height = $state(H)
  // Circles stay round although the drawing is stretched.
  const squeeze = $derived(`scale(${W / width} ${H / height})`)

  function set(b: S['EqBand'], freq: number, gain: number) {
    b.freq = Math.round(clamp(freq, MIN, MAX))
    if (b.kind !== 'notch') b.gain_db = Math.round(clamp(gain, -RANGE, RANGE) * 10) / 10
    onchange()
  }
  function drag(e: PointerEvent) {
    if (!dragging || !svg) return
    const box = svg.getBoundingClientRect()
    const px = ((e.clientX - box.left) / box.width) * W
    const py = ((e.clientY - box.top) / box.height) * H
    const b = eq.bands[selected]!
    const db = ((H / 2 - py) / (H / 2)) * RANGE
    if (dragging === 'range') stretch(b, db - b.gain_db)
    else set(b, hz(px), db)
  }
  function stretch(b: S['EqBand'], db: number) {
    if (!b.dynamic) return
    b.dynamic.range_db = Math.round(clamp(db, -24, 24) * 2) / 2
    onchange()
  }
  function key(e: KeyboardEvent, i: number) {
    const b = eq.bands[i]!
    const step = e.shiftKey ? 3 : 1
    const moves: Record<string, () => void> = {
      ArrowUp: () => set(b, b.freq, b.gain_db + 0.5 * step),
      ArrowDown: () => set(b, b.freq, b.gain_db - 0.5 * step),
      ArrowRight: () => set(b, b.freq * Math.pow(1.06, step), b.gain_db),
      ArrowLeft: () => set(b, b.freq / Math.pow(1.06, step), b.gain_db),
    }
    if (!moves[e.key] || disabled) return
    e.preventDefault()
    moves[e.key]!()
  }
  const name = (f: number) => (f >= 1000 ? `${f / 1000}k` : `${f}`)
</script>

<div class="relative rounded-md bg-raised" bind:clientWidth={width} bind:clientHeight={height}>
  <canvas bind:this={canvas} class="absolute inset-px size-[calc(100%-2px)]" aria-hidden="true"
  ></canvas>
  <svg
    bind:this={svg}
    viewBox="0 0 {W} {H}"
    preserveAspectRatio="none"
    class="relative block h-64 w-full touch-none rounded-md border border-line sm:h-80 {eq.enabled
      ? ''
      : 'opacity-60'}"
    onpointermove={drag}
    onpointerup={() => (dragging = '')}
    onpointercancel={() => (dragging = '')}
    role="group"
    aria-label={t('sound.eq')}
  >
    {#each [50, 100, 200, 500, 1000, 2000, 5000, 10000] as f (f)}
      <line
        x1={x(f)}
        x2={x(f)}
        y1="0"
        y2={H}
        class="stroke-line"
        vector-effect="non-scaling-stroke"
      />
    {/each}
    {#each [-12, -6, 0, 6, 12] as db (db)}
      <line
        x1="0"
        x2={W}
        y1={y(db)}
        y2={y(db)}
        class={db ? 'stroke-line' : 'stroke-soft'}
        vector-effect="non-scaling-stroke"
      />
    {/each}
    <path d="{band}L{W} {H / 2}L0 {H / 2}Z" class="fill-accent" fill-opacity=".14" />
    {#if reach}<path d={reach} class="fill-accent" fill-opacity=".22" />{/if}
    <path
      d={total}
      fill="none"
      class="stroke-accent"
      stroke-width={moving ? 1.25 : 2.5}
      stroke-dasharray={moving ? '5 4' : undefined}
      stroke-linejoin="round"
      vector-effect="non-scaling-stroke"
    />
    {#if moving}
      <path
        d={actual}
        fill="none"
        class="stroke-accent"
        stroke-width="2.5"
        stroke-linejoin="round"
        vector-effect="non-scaling-stroke"
      />
    {/if}
    {const chosen = $derived(eq.bands[selected])}
    {#if moves(chosen)}
      {const range = $derived(chosen.dynamic.range_db ?? 0)}
      <g
        transform="translate({x(chosen.freq)} {y(
          clamp(chosen.gain_db + range, -RANGE, RANGE),
        )}) {squeeze}"
        role="slider"
        tabindex={disabled ? -1 : 0}
        aria-label={t('sound.range')}
        aria-valuenow={range}
        aria-valuemin={-24}
        aria-valuemax={24}
        aria-valuetext="{range} dB"
        aria-disabled={disabled}
        class={disabled ? '' : 'cursor-ns-resize'}
        onkeydown={(e) => {
          const step = { ArrowUp: 0.5, ArrowDown: -0.5 }[e.key]
          if (!step || disabled) return
          e.preventDefault()
          stretch(chosen, range + step * (e.shiftKey ? 3 : 1))
        }}
        onpointerdown={(e) => {
          if (disabled) return
          dragging = 'range'
          svg?.setPointerCapture(e.pointerId)
        }}
      >
        <circle r="18" fill="transparent" />
        <path d="M0 -9L9 0L0 9L-9 0Z" class="fill-raised stroke-accent" stroke-width="2" />
      </g>
    {/if}
    {#each eq.bands as b, i (i)}
      <g
        transform="translate({x(b.freq)} {y(b.kind === 'notch' ? 0 : b.gain_db)}) {squeeze}"
        role="slider"
        tabindex={disabled ? -1 : 0}
        aria-label="{t('sound.band')} {i + 1}"
        aria-valuenow={b.gain_db}
        aria-valuemin={-RANGE}
        aria-valuemax={RANGE}
        aria-valuetext="{b.freq} Hz, {b.gain_db} dB"
        aria-disabled={disabled}
        class={disabled ? '' : 'cursor-grab'}
        opacity={b.enabled ? 1 : 0.4}
        onfocus={() => (selected = i)}
        onkeydown={(e) => key(e, i)}
        onpointerdown={(e) => {
          selected = i
          if (disabled) return
          dragging = 'gain'
          svg?.setPointerCapture(e.pointerId)
        }}
        ondblclick={() => !disabled && set(b, b.freq, 0)}
      >
        <circle r="22" fill="transparent" />
        <circle
          r="12"
          class={selected === i ? 'fill-accent stroke-raised' : 'fill-raised stroke-accent'}
          stroke-width="2"
        />
        <text
          text-anchor="middle"
          dy="4.5"
          class="text-[13px] font-semibold {selected === i ? 'fill-on-accent' : 'fill-ink'}"
        >
          {i + 1}
        </text>
      </g>
    {/each}
  </svg>
  {#each [50, 100, 200, 500, 1000, 2000, 5000, 10000] as f (f)}
    <span
      class="num pointer-events-none absolute bottom-1 pl-1 text-xs text-soft {f === 200 ||
      f === 2000 ||
      f === 50
        ? 'max-sm:hidden'
        : ''}"
      style:left="{x(f) / 10}%"
    >
      {name(f)}
    </span>
  {/each}
  {#each [-12, -6, 6, 12] as db (db)}
    <span
      class="num pointer-events-none absolute right-1.5 -translate-y-1/2 text-xs text-soft"
      style:top="{(y(db) / H) * 100}%"
    >
      {db > 0 ? '+' : ''}{db}
    </span>
  {/each}
</div>
{#if spectrum}
  <p class="hint flex flex-wrap gap-x-5 gap-y-1">
    <span class="flex items-center gap-2">
      <span class="h-3 w-5 rounded-sm bg-ink/20"></span>{t('sound.after')}
    </span>
    <span class="flex items-center gap-2">
      <span class="w-5 border-t border-soft"></span>{t('sound.before')}
    </span>
  </p>
{/if}

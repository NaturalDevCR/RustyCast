<script lang="ts">
  import type { S } from '../lib/api'
  import { bandDb } from '../lib/eq'
  import { t } from '../lib/i18n.svelte'

  let {
    eq,
    highPass,
    selected = $bindable(),
    disabled,
    onchange,
  }: {
    eq: { enabled: boolean; bands: S['EqBand'][] }
    highPass: { enabled: boolean; freq: number }
    selected: number
    disabled: boolean
    onchange: () => void
  } = $props()

  const W = 1000
  const H = 320
  const RANGE = 18
  const MIN = 20
  const MAX = 20_000
  const x = (hz: number) => (Math.log(hz / MIN) / Math.log(MAX / MIN)) * W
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
  const total = $derived(
    path((p) => cut(p) + (eq.enabled ? eq.bands.reduce((sum, b) => sum + bandDb(b, p), 0) : 0)),
  )
  const band = $derived(eq.bands[selected] ? path((p) => bandDb(eq.bands[selected]!, p)) : '')

  let svg = $state<SVGSVGElement>()
  let dragging = $state(false)
  let width = $state(1000)
  // Circles stay round although the drawing is stretched.
  const squeeze = $derived(width / W)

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
    set(eq.bands[selected]!, hz(px), ((H / 2 - py) / (H / 2)) * RANGE)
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

<div class="relative" bind:clientWidth={width}>
  <svg
    bind:this={svg}
    viewBox="0 0 {W} {H}"
    preserveAspectRatio="none"
    class="h-64 w-full touch-none rounded-md border border-line bg-raised sm:h-80 {eq.enabled
      ? ''
      : 'opacity-60'}"
    onpointermove={drag}
    onpointerup={() => (dragging = false)}
    onpointercancel={() => (dragging = false)}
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
    <path
      d={total}
      fill="none"
      class="stroke-accent"
      stroke-width="2.5"
      stroke-linejoin="round"
      vector-effect="non-scaling-stroke"
    />
    {#each eq.bands as b, i (i)}
      <g
        transform="translate({x(b.freq)} {y(b.kind === 'notch' ? 0 : b.gain_db)}) scale({1 /
          squeeze} 1)"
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
          dragging = true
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

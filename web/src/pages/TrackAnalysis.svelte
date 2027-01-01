<script lang="ts">
  import { Flag, Play, X } from '@lucide/svelte'
  import { api, ok, type S } from '../lib/api'
  import { attempt } from '../lib/toast.svelte'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { clock } from '../lib/format'
  import Field from '../ui/Field.svelte'

  let {
    map = $bindable(),
    track,
    excluded,
    manager,
    length,
    position,
    until,
    mix,
    play,
    setStart,
  }: {
    map: S['Structure']
    track: number
    excluded: boolean
    manager: boolean
    length: number
    position: number
    until: number
    mix: number
    play: (time: number) => void
    setStart: (time: number) => void
  } = $props()
  const params = $derived({ path: { track } })
  const url = '/api/v1/tracks/{track}/structure'
  const dimensions = ['rhythm', 'bass', 'voice', 'density', 'level', 'movement'] as const
  const kinds = [
    'verse',
    'rhythm',
    'chorus',
    'pre_chorus',
    'bridge',
    'intro',
    'instrumental',
    'build',
    'drop',
    'break',
    'outro',
    'speech',
  ] as const
  let dimension = $state<(typeof dimensions)[number]>('rhythm')
  let kind = $state<(typeof kinds)[number] | 'reject'>('verse')
  let seconds = $state(0)
  let saving = $state(false)
  let retry = $state(0)
  const busy = $derived(saving || map.processing)
  const percent = (v: number) => Math.round(100 * v)
  const valid = $derived(Number.isFinite(seconds) && seconds >= 0 && seconds < length)
  const local = $derived(map.profiles[Math.floor(position / 2)])
  function here() {
    seconds = Math.round(position * 100) / 100
  }
  async function update(request: () => Promise<S['Structure']>) {
    if (busy) return
    saving = true
    try {
      await attempt(async () => {
        map = await request()
      }, t('saved'))
    } finally {
      saving = false
    }
  }
  const select = (deep: boolean) => update(() => ok(api.POST(url, { params, body: { deep } })))
  const save = (marks: S['Mark'][]) => update(() => ok(api.PUT(url, { params, body: { marks } })))
  function mark() {
    if (!valid) return
    const marks = map.marks.filter((m) => Math.abs(m.time - seconds) >= 0.75)
    marks.push({ time: seconds, kind: kind === 'reject' ? null : kind })
    void save(marks)
  }
  $effect(() => {
    if (!map.processing) return
    const options = { params }
    let stopped = false
    const timer = setTimeout(
      async () => {
        try {
          const next = await ok(api.GET(url, options))
          if (!stopped) {
            map = next
            retry = 0
          }
        } catch {
          if (!stopped) retry++
        }
      },
      Math.min(15000, 2500 * (1 + retry)),
    )
    return () => {
      stopped = true
      clearTimeout(timer)
    }
  })
</script>

{#snippet modules()}
  {#if manager && live.can('admin')}
    <a class="underline" href="/admin/modules">{t('nav.admin')} › {t('admin.modules')}</a>
  {/if}
{/snippet}

<div class="grid min-w-0 gap-3 rounded-lg border border-line p-3">
  {#if map.energy.length || map.sections.length}
    <div class="flex flex-wrap justify-between gap-2">
      <h3>{t('entry.profile')}</h3>
      {#if manager && length >= 30 && length <= 600}
        <div role="group" aria-label={t('entry.detect')} class="flex flex-wrap gap-1">
          {#each [false, true] as deep (deep)}
            <button
              type="button"
              class="btn {map.deep === deep ? 'btn-primary' : 'btn-quiet'}"
              disabled={busy ||
                map.deep === deep ||
                (deep && (excluded || !map.available) && !map.cached)}
              aria-pressed={map.deep === deep}
              onclick={() => select(deep)}
            >
              {t(deep ? 'entry.deep' : 'entry.standard')}
            </button>
          {/each}
        </div>
      {/if}
    </div>
    {#if map.cached}
      <div class="flex flex-wrap items-center gap-2 text-xs">
        <span class="tag">{map.separator === 'small' ? 'Stem Fission Small' : 'Demucs'}</span>
        {#if map.stems}<span class="tag">{t('deep.stems_ready')}</span>{/if}
      </div>
    {/if}
    {#if map.processing}
      <p role="status" class="hint">{t(retry ? 'reconnecting' : 'entry.wait')}</p>
    {:else if map.failed}
      <p role="alert" class="hint">{t('entry.problem')} {@render modules()}</p>
    {:else if manager && length >= 30 && length <= 600}
      <p class="hint">
        {t(
          map.cached
            ? 'entry.cached'
            : excluded
              ? 'filter.deep_excluded'
              : map.available
                ? 'entry.deep_help'
                : 'entry.missing',
        )}
        {#if !map.cached && (excluded || !map.available)}{@render modules()}{/if}
      </p>
    {/if}
    {#if map.evidence}
      <div class="hint flex flex-wrap gap-x-3 gap-y-1">
        <strong>{t('entry.confidence')}</strong>
        {#each ['tempo', 'bar', 'voice'] as metric (metric)}
          <span>
            {t(`entry.${metric as keyof S['Evidence']}`)}
            {percent(map.evidence[metric as keyof S['Evidence']])}%
          </span>
        {/each}
      </div>
    {/if}
    {#if map.energy.length}
      <div class="relative flex h-14 items-end gap-px pb-2" aria-hidden="true">
        {#each map.energy as e, i (i)}
          <div
            class="min-w-0 grow rounded-t-sm bg-accent/75"
            style:height="{e * 10}%"
            title="{clock(i * 4)} · E{e}"
          ></div>
        {/each}
        {#each map.vocals as v, i (i)}
          <div
            class="absolute bottom-0 h-1 rounded bg-ink"
            style:left="{(v[0]! / length) * 100}%"
            style:width="{((Math.min(length, v[1]!) - v[0]!) / length) * 100}%"
          ></div>
        {/each}
        <div class="absolute inset-y-0 w-px bg-ink" style:left="{(position / length) * 100}%"></div>
      </div>
      <p class="hint">{t('entry.profile_hint')}</p>
    {/if}
    {#if map.profiles.length}
      <details>
        <summary class="cursor-pointer font-medium">{t('entry.dimensions')}</summary>
        <div class="my-2 flex flex-wrap gap-1">
          {#each dimensions as d (d)}
            <button
              type="button"
              class="btn {d === dimension ? 'btn-primary' : 'btn-quiet'}"
              aria-pressed={d === dimension}
              onclick={() => (dimension = d)}
            >
              {t(`entry.${d}`)}
              {percent(local?.[d] ?? 0)}%
            </button>
          {/each}
        </div>
        <div class="relative flex h-14 items-end gap-px">
          {#each map.profiles as frame, i (i)}
            {const h = $derived(percent(frame[dimension]))}
            <button
              type="button"
              class="relative h-full min-w-0 grow hover:bg-accent/25"
              title="{clock(i * 2)} · {h}%"
              aria-label="{clock(i * 2)} · {h}%"
              onclick={() => play(i * 2)}
            >
              <span
                class="absolute inset-x-0 rounded-sm bg-accent/80"
                style:height="{dimension === 'movement' ? Math.abs(h) / 2 : Math.max(h, 2)}%"
                style:bottom="{dimension === 'movement' ? 50 + Math.min(h, 0) / 2 : 0}%"
              ></span>
            </button>
          {/each}
          <div
            class="pointer-events-none absolute inset-y-0 w-px bg-ink"
            style:left="{(position / length) * 100}%"
          ></div>
        </div>
        <p class="hint">{t('entry.measure')}</p>
      </details>
    {/if}
    <div class="flex flex-wrap gap-2">
      {#each map.sections as section (section.time)}
        {const label = $derived(
          t('entry.at', { section: t(`entry.${section.kind}`), time: clock(section.time) }),
        )}
        <div class="flex items-center rounded-md border border-line">
          <button
            type="button"
            class="btn btn-quiet"
            disabled={section.time >= until}
            title={t('entry.boundary', { p: percent(section.confidence) })}
            onclick={() => {
              seconds = Math.round(section.time * 100) / 100
              play(section.time)
            }}
          >
            <Play size={14} />{label} · E{section.energy} · {section.manual
              ? t('entry.revised')
              : percent(section.confidence) + '%'}
          </button>
          {#if manager && section.confidence >= 0.55 && section.time + 0.1 < mix}
            <button
              type="button"
              class="icon-btn"
              title={t('entry.use')}
              aria-label="{t('entry.use')} · {label}"
              onclick={() => setStart(section.time)}
            >
              <Flag size={14} />
            </button>
          {/if}
        </div>
      {/each}
    </div>
  {/if}
  {#if manager}
    <details>
      <summary class="cursor-pointer font-medium">{t('entry.edit')}</summary>
      <p class="hint my-2">{t('entry.editor_help')}</p>
      <div class="flex flex-wrap items-end gap-2">
        <Field label={t('entry.position')}>
          <input
            class="input num w-28"
            type="number"
            min="0"
            max={length}
            step="0.01"
            bind:value={seconds}
          />
        </Field>
        <button type="button" class="btn" onclick={here}>{t('entry.here')}</button>
        <Field label={t('entry.type')}>
          <select class="input" bind:value={kind}>
            {#each [...kinds, 'reject'] as k (k)}
              <option value={k}>{t(`entry.${k as typeof kind}`)}</option>
            {/each}
          </select>
        </Field>
        <button type="button" class="btn btn-primary" disabled={!valid || busy} onclick={mark}>
          {t('entry.saved')}
        </button>
      </div>
      <div class="mt-2 flex flex-wrap gap-1">
        {#each map.marks as m (m.time)}
          {const label = $derived(`${t(`entry.${m.kind ?? 'reject'}`)} · ${m.time.toFixed(2)} s`)}
          <button
            type="button"
            class="btn btn-quiet"
            aria-label="{t('entry.remove')} · {label}"
            disabled={busy}
            onclick={() => save(map.marks.filter((x) => x.time !== m.time))}
          >
            {label}<X size={14} />
          </button>
        {/each}
      </div>
    </details>
  {/if}
</div>

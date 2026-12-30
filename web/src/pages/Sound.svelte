<script lang="ts">
  import { Headphones, ListMusic, Save, Square, Trash2, Undo2 } from '@lucide/svelte'
  import { onDestroy } from 'svelte'
  import { api, ok, type S } from '../lib/api'
  import { monitor } from '../lib/audio.svelte'
  import { draft, type Full } from '../lib/full'
  import { presetName, t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { attempt } from '../lib/toast.svelte'
  import { ask } from '../ui/ask.svelte'
  import Check from '../ui/Check.svelte'
  import Dialog from '../ui/Dialog.svelte'
  import EqGraph from '../ui/EqGraph.svelte'
  import Field from '../ui/Field.svelte'
  import Meter from '../ui/Meter.svelte'
  import Slider from '../ui/Slider.svelte'

  let { id }: { id: number } = $props()
  const params = $derived({ path: { station: id } })
  const station = $derived(live.stations.get(id)!)
  const locked = $derived(!live.can('manager'))

  let d = $state<Full<S['DspSettings']> | null>(null)
  let saved = $state('')
  let presets = $state.raw<S['PresetInfo'][]>([])
  let selected = $state(0)
  let naming = $state(false)
  let name = $state('')
  const dirty = $derived(d !== null && JSON.stringify(d) !== saved)
  const m = $derived(live.meters)
  let analyzer = $state(localStorage.getItem('spectrum') !== 'off')
  const custom = $derived(presets.find((p) => !p.builtin && p.name === station.preset))

  function take(sound: S['Sound']) {
    d = draft(sound.active)
    saved = JSON.stringify(sound.saved)
  }
  const loadPresets = async () => (presets = await ok(api.GET('/api/v1/presets')))
  $effect(() => {
    const p = params
    attempt(async () => {
      await loadPresets()
      const sound = await ok(api.GET('/api/v1/stations/{station}/dsp', { params: p }))
      if (p === params) take(sound)
    })
  })
  $effect(() => live.meter(id))
  onDestroy(() => live.meter(null))

  // Keep saves and preset choices ordered with previews. Coalesce slider events while
  // a request is pending, but never drop an explicit Save or overwrite a newer edit.
  let writes = Promise.resolve()
  let revision = 0
  function changed() {
    const p = params
    const edit = ++revision
    writes = writes.then(async () => {
      if (edit !== revision || p !== params) return
      const settings = $state.snapshot(d) as S['DspSettings']
      const body = { settings, save: false }
      await attempt(() => ok(api.PUT('/api/v1/stations/{station}/dsp', { params: p, body })))
      await new Promise((r) => setTimeout(r, 80))
    })
  }

  function commit(preset?: string) {
    const p = params
    const edit = ++revision
    const settings = $state.snapshot(d) as S['DspSettings']
    const result = writes.then(() =>
      attempt(
        async () => {
          const sound =
            preset === undefined
              ? await ok(
                  api.PUT('/api/v1/stations/{station}/dsp', {
                    params: p,
                    body: { settings, save: true },
                  }),
                )
              : await ok(
                  api.POST('/api/v1/stations/{station}/dsp/preset', {
                    params: p,
                    body: { preset },
                  }),
                )
          if (p !== params) return
          if (edit === revision) take(sound)
          else saved = JSON.stringify(sound.saved)
        },
        preset === undefined ? t('saved') : undefined,
      ),
    )
    writes = result.then(() => {})
    return result
  }
  const save = () => commit()
  function revert() {
    d = JSON.parse(saved) as Full<S['DspSettings']>
    changed()
  }
  const choose = (preset: string) => commit(preset)
  async function savePreset(e: SubmitEvent) {
    e.preventDefault()
    await attempt(async () => {
      const settings = $state.snapshot(d) as S['DspSettings']
      const { id } = await ok(api.POST('/api/v1/presets', { body: { name, settings } }))
      await loadPresets()
      if (!(await choose(String(id)))) return
      naming = false
    }, t('saved'))
  }
  async function deletePreset() {
    if (!custom || !(await ask(t('preset.delete_ask', { name: custom.name }), t('delete')))) return
    const path = { preset: Number(custom.id) }
    await attempt(async () => {
      await ok(api.DELETE('/api/v1/presets/{preset}', { params: { path } }))
      await loadPresets()
    })
  }

  const BANDS = ['low', 'lowmid', 'highmid', 'high'] as const
  const crossover = (i: number, side: -1 | 1) => {
    const other = d!.multiband.crossovers[i + side]
    return other === undefined ? (side < 0 ? 40 : 16_000) : side < 0 ? other * 1.3 : other / 1.3
  }
</script>

<header class="flex flex-wrap items-center gap-3">
  <h1 class="grow">{t('nav.sound')}</h1>
  <button class="btn" onclick={() => monitor.toggleStation(station)} disabled={!station.enabled}>
    {#if monitor.station === id}<Square size={18} />{:else}<Headphones size={18} />{/if}{t(
      'listen',
    )}
  </button>
  {#if !locked}
    <button class="btn" onclick={revert} disabled={!dirty}><Undo2 size={18} />{t('revert')}</button>
    <button class="btn btn-primary" onclick={save} disabled={!dirty}>
      <Save size={18} />{t('save')}
    </button>
  {/if}
</header>

{#if d}
  <div class="flex flex-wrap items-end gap-3">
    <Field label={t('preset')} class="grow sm:max-w-xs">
      <select
        class="input"
        disabled={!live.can('operator')}
        value={presets.find((p) => p.name === station.preset)?.id ?? ''}
        onchange={(e) => choose(e.currentTarget.value)}
      >
        {#if !station.preset}<option value="" disabled>{t('sound.custom')}</option>{/if}
        {#each presets as p (p.id)}<option value={p.id}>{presetName(p.name)}</option>{/each}
      </select>
    </Field>
    {#if !locked}
      <button class="btn" onclick={() => ((name = custom?.name ?? ''), (naming = true))}>
        {t('preset.save')}
      </button>
      {#if custom}
        <button class="icon-btn" onclick={deletePreset} aria-label={t('preset.delete')}>
          <Trash2 size={18} />
        </button>
      {/if}
      <div class="ml-auto">
        <Check label={t('sound.bypass')} bind:checked={d.bypass} onchange={changed} />
      </div>
    {/if}
  </div>
  {#if station.playlist_sound}
    {const own = $derived(station.playlist_sound)}
    <section class="panel flex items-center gap-3 p-4" role="status">
      <ListMusic size={20} class="shrink-0 text-soft" />
      <div>
        <h2>{t('sound.playlist', { name: own.name, preset: presetName(own.preset) })}</h2>
        <p class="hint">{t('sound.playlist_hint')}</p>
      </div>
    </section>
  {/if}
  {#if dirty}<p class="hint" role="status">{t('sound.unsaved')}</p>{/if}

  <section
    class="panel grid gap-x-6 gap-y-3 p-4 sm:grid-cols-2 lg:grid-cols-3"
    aria-label={t('sound.meters')}
  >
    <Meter label={t('sound.input')} value={m?.input_peak_db} min={-60} max={0} unit="dBFS" />
    <Meter label={t('sound.momentary')} value={m?.momentary_lufs} min={-50} max={0} unit="LUFS" />
    <Meter label={t('sound.short')} value={m?.short_term_lufs} min={-50} max={0} unit="LUFS" />
    <Meter label={t('sound.agc_gain')} value={m?.agc_gain_db} min={-15} max={15} from={0} />
    <Meter
      label={t('sound.limiter_reduction')}
      value={m ? -Math.abs(m.limiter_reduction_db) : undefined}
      min={-12}
      max={0}
      from={0}
    />
    <Meter
      label={t('sound.output')}
      value={m?.output_peak_db}
      min={-60}
      max={0}
      unit="dBFS"
      hot={-0.1}
    />
  </section>

  <section class="panel grid gap-4 p-4 {d.bypass ? 'opacity-60' : ''}">
    <div class="flex flex-wrap items-center justify-between gap-x-6 gap-y-1">
      <h2 class="grow">{t('sound.eq')}</h2>
      <Check
        label={t('sound.analyzer')}
        bind:checked={analyzer}
        onchange={() => localStorage.setItem('spectrum', analyzer ? 'on' : 'off')}
      />
      <Check
        label={t('enabled')}
        bind:checked={d.eq.enabled}
        disabled={locked}
        onchange={changed}
      />
    </div>
    <EqGraph
      eq={d.eq}
      highPass={d.high_pass}
      bind:selected
      disabled={locked}
      onchange={changed}
      spectrum={analyzer ? live.spectrum : null}
      change={m?.eq_change_db}
    />
    {#if d.eq.bands[selected]}
      {const b = $derived(d.eq.bands[selected]!)}
      <div class="grid items-end gap-x-6 gap-y-3 sm:grid-cols-2 lg:grid-cols-5">
        <Check
          label="{t('sound.band')} {selected + 1}"
          bind:checked={b.enabled}
          disabled={locked}
          onchange={changed}
        />
        <Field label={t('sound.shape')}>
          <select class="input" bind:value={b.kind} disabled={locked} onchange={changed}>
            {#each ['bell', 'low_shelf', 'high_shelf', 'notch'] as const as k (k)}
              <option value={k}>{t(`eq.${k}`)}</option>
            {/each}
          </select>
        </Field>
        <Slider
          label={t('sound.freq')}
          bind:value={b.freq}
          min={20}
          max={20000}
          step={1}
          unit="Hz"
          log
          disabled={locked}
          onchange={changed}
        />
        <Slider
          label={t('sound.gain')}
          bind:value={b.gain_db}
          min={-24}
          max={24}
          step={0.1}
          unit="dB"
          disabled={locked || b.kind === 'notch'}
          onchange={changed}
        />
        <Slider
          label={t('sound.q')}
          bind:value={b.q}
          min={0.1}
          max={18}
          step={0.01}
          log
          disabled={locked}
          onchange={changed}
        />
      </div>
      <div class="grid gap-3 rounded-lg border border-line p-4">
        <Check
          label={t('sound.dynamic')}
          hint={t('sound.dynamic_hint')}
          bind:checked={b.dynamic.enabled}
          disabled={locked || b.kind === 'notch'}
          onchange={changed}
        />
        {#if b.dynamic.enabled && b.kind !== 'notch'}
          <div class="grid gap-x-6 gap-y-3 sm:grid-cols-2 lg:grid-cols-4">
            <Slider
              label={t('sound.range')}
              bind:value={b.dynamic.range_db}
              min={-24}
              max={24}
              step={0.5}
              unit="dB"
              disabled={locked}
              onchange={changed}
            />
            <Slider
              label={t('sound.threshold')}
              bind:value={b.dynamic.threshold_db}
              min={-80}
              max={0}
              step={0.5}
              unit="dB"
              disabled={locked}
              onchange={changed}
            />
            <Slider
              label={t('sound.attack')}
              bind:value={b.dynamic.attack_ms}
              min={0.5}
              max={500}
              step={0.5}
              unit="ms"
              log
              disabled={locked}
              onchange={changed}
            />
            <Slider
              label={t('sound.release')}
              bind:value={b.dynamic.release_ms}
              min={10}
              max={3000}
              step={1}
              unit="ms"
              log
              disabled={locked}
              onchange={changed}
            />
          </div>
          <div class="grid gap-x-6 gap-y-3 sm:grid-cols-2">
            <Meter
              label={t('sound.level')}
              value={m?.eq_level_db[selected]}
              min={-80}
              max={0}
              mark={b.dynamic.threshold_db}
            />
            <Meter
              label={t('sound.change')}
              value={m?.eq_change_db[selected]}
              min={-24}
              max={24}
              from={0}
            />
          </div>
        {/if}
      </div>
    {/if}
    <p class="hint">{t('sound.eq_hint')}</p>
    <div class="grid items-end gap-x-6 gap-y-3 border-t border-line pt-4 sm:grid-cols-2">
      <Check
        label={t('sound.high_pass')}
        hint={t('sound.high_pass_hint')}
        bind:checked={d.high_pass.enabled}
        disabled={locked}
        onchange={changed}
      />
      <Slider
        label={t('sound.freq')}
        bind:value={d.high_pass.freq}
        min={10}
        max={500}
        step={1}
        unit="Hz"
        log
        disabled={locked || !d.high_pass.enabled}
        onchange={changed}
      />
    </div>
  </section>

  <div class="grid items-start gap-5 lg:grid-cols-2 {d.bypass ? 'opacity-60' : ''}">
    <section class="panel grid gap-3 p-4">
      <div class="flex items-center justify-between">
        <h2>{t('sound.agc')}</h2>
        <Check
          label={t('enabled')}
          bind:checked={d.agc.enabled}
          disabled={locked}
          onchange={changed}
        />
      </div>
      <p class="hint">{t('sound.agc_hint')}</p>
      <Slider
        label={t('sound.target')}
        bind:value={d.agc.target_lufs}
        min={-40}
        max={-8}
        step={0.5}
        unit="LUFS"
        disabled={locked}
        onchange={changed}
      />
      <Slider
        label={t('sound.boost')}
        bind:value={d.agc.max_boost_db}
        min={0}
        max={24}
        step={0.5}
        unit="dB"
        disabled={locked}
        onchange={changed}
      />
      <Slider
        label={t('sound.cut')}
        bind:value={d.agc.max_cut_db}
        min={0}
        max={24}
        step={0.5}
        unit="dB"
        disabled={locked}
        onchange={changed}
      />
      <Slider
        label={t('sound.speed')}
        bind:value={d.agc.speed_db_per_sec}
        min={0.1}
        max={12}
        step={0.1}
        unit="dB/s"
        log
        disabled={locked}
        onchange={changed}
      />
      <Slider
        label={t('sound.gate')}
        bind:value={d.agc.gate_lufs}
        min={-70}
        max={-20}
        step={1}
        unit="LUFS"
        disabled={locked}
        onchange={changed}
      />
    </section>

    <div class="grid gap-5">
      <section class="panel grid gap-3 p-4">
        <h2>{t('sound.limiter')}</h2>
        <Slider
          label={t('sound.drive')}
          bind:value={d.limiter.drive_db}
          min={-12}
          max={18}
          step={0.5}
          unit="dB"
          disabled={locked}
          onchange={changed}
        />
        <Slider
          label={t('sound.ceiling')}
          bind:value={d.limiter.ceiling_dbtp}
          min={-12}
          max={-0.1}
          step={0.1}
          unit="dBTP"
          disabled={locked}
          onchange={changed}
        />
        <Slider
          label={t('sound.release')}
          bind:value={d.limiter.release_ms}
          min={10}
          max={2000}
          step={1}
          unit="ms"
          log
          disabled={locked}
          onchange={changed}
        />
      </section>
      <section class="panel grid gap-3 p-4">
        <div class="flex items-center justify-between">
          <h2>{t('sound.stereo')}</h2>
          <Check
            label={t('enabled')}
            bind:checked={d.stereo.enabled}
            disabled={locked}
            onchange={changed}
          />
        </div>
        <Slider
          label={t('sound.width')}
          bind:value={d.stereo.width}
          min={0}
          max={2}
          step={0.05}
          disabled={locked}
          onchange={changed}
        />
        <Slider
          label={t('sound.mono')}
          bind:value={d.stereo.mono_below_hz}
          min={0}
          max={500}
          step={5}
          unit="Hz"
          disabled={locked}
          onchange={changed}
        />
      </section>
    </div>
  </div>

  <section class="panel grid gap-4 p-4 {d.bypass ? 'opacity-60' : ''}">
    <div class="flex items-center justify-between">
      <h2>{t('sound.multiband')}</h2>
      <Check
        label={t('enabled')}
        bind:checked={d.multiband.enabled}
        disabled={locked}
        onchange={changed}
      />
    </div>
    <div class="grid gap-6 sm:grid-cols-2 xl:grid-cols-4">
      {#each d.multiband.bands as b, i (i)}
        <div class="grid content-start gap-2">
          <h3>{t(`sound.${BANDS[i]!}`)}</h3>
          <Meter
            label={t('sound.reduction')}
            value={m && d.multiband.enabled ? -Math.abs(m.band_reduction_db[i] ?? 0) : undefined}
            min={-18}
            max={0}
            from={0}
          />
          <Slider
            label={t('sound.threshold')}
            bind:value={b.threshold_db}
            min={-60}
            max={0}
            step={0.5}
            unit="dB"
            disabled={locked}
            onchange={changed}
          />
          <Slider
            label={t('sound.ratio')}
            bind:value={b.ratio}
            min={1}
            max={20}
            step={0.1}
            unit=": 1"
            log
            disabled={locked}
            onchange={changed}
          />
          <Slider
            label={t('sound.attack')}
            bind:value={b.attack_ms}
            min={0.5}
            max={500}
            step={0.5}
            unit="ms"
            log
            disabled={locked}
            onchange={changed}
          />
          <Slider
            label={t('sound.release')}
            bind:value={b.release_ms}
            min={10}
            max={3000}
            step={1}
            unit="ms"
            log
            disabled={locked}
            onchange={changed}
          />
          <Slider
            label={t('sound.makeup')}
            bind:value={b.makeup_db}
            min={-12}
            max={18}
            step={0.5}
            unit="dB"
            disabled={locked}
            onchange={changed}
          />
          {#if i < 3}
            <Slider
              label={t('sound.crossover')}
              bind:value={d.multiband.crossovers[i]!}
              min={Math.round(crossover(i, -1))}
              max={Math.round(crossover(i, 1))}
              step={1}
              unit="Hz"
              log
              disabled={locked}
              onchange={changed}
            />
          {/if}
        </div>
      {/each}
    </div>
  </section>
{/if}

{#if naming}
  <Dialog title={t('preset.save')} onclose={() => (naming = false)}>
    <form class="grid gap-4" onsubmit={savePreset}>
      <Field label={t('name')} hint={t('preset.save_hint')}>
        <input class="input" bind:value={name} required maxlength="60" />
      </Field>
      <button class="btn btn-primary justify-self-end">{t('save')}</button>
    </form>
  </Dialog>
{/if}

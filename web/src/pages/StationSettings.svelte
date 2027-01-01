<script lang="ts">
  import { Plus, Trash2 } from '@lucide/svelte'
  import { api, ok, type S } from '../lib/api'
  import { full, type Full } from '../lib/full'
  import { presetName, t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { route } from '../lib/route.svelte'
  import { attempt } from '../lib/toast.svelte'
  import { ask } from '../ui/ask.svelte'
  import Check from '../ui/Check.svelte'
  import Field from '../ui/Field.svelte'
  import Range from '../ui/Range.svelte'
  import SaveBar from '../ui/SaveBar.svelte'
  import AutoDjSettings from './AutoDjSettings.svelte'
  import Windows from '../ui/Windows.svelte'

  let { id }: { id: number } = $props()
  const params = $derived({ path: { station: id } })
  let station = $state<Full<S['StationUpdate']> | null>(null)
  let saved = $state('')
  let presets = $state.raw<S['PresetInfo'][]>([])
  const changed = $derived(station !== null && JSON.stringify(station) !== saved)
  const s = $derived(station?.settings)

  function take({ name, slug, description, enabled, settings }: S['Station']) {
    const x = { name, slug, description, enabled, settings }
    saved = JSON.stringify(x)
    station = full(x)
  }
  $effect(() => {
    attempt(async () => {
      presets = await ok(api.GET('/api/v1/presets'))
      take(await ok(api.GET('/api/v1/stations/{station}/settings', { params })))
    })
  })

  async function save(e: SubmitEvent) {
    e.preventDefault()
    const body = $state.snapshot(station) as S['StationUpdate']
    await attempt(async () => {
      take(await ok(api.PUT('/api/v1/stations/{station}/settings', { params, body })))
    }, t('saved'))
  }
  async function remove() {
    const name = live.stations.get(id)?.name ?? ''
    if (!(await ask(t('station.delete_ask', { name }), t('delete')))) return
    await attempt(async () => {
      await ok(api.DELETE('/api/v1/stations/{station}', { params }))
      route.go('/', true)
    })
  }

  const MP3 = [64, 80, 96, 112, 128, 160, 192, 224, 256, 320]
  const OPUS = [24, 32, 48, 64, 96, 128, 160, 192, 256, 320]

  function addOutput() {
    const used = s!.outputs.map((o) => o.id)
    let name = 'mp3'
    for (let n = 2; used.includes(name); n++) name = `mp3-${n}`
    s!.outputs.push({ id: name, format: 'mp3', bitrate: 128 })
  }
  function setFormat(i: number, format: string) {
    const old = s!.outputs[i]!
    // Follow the format with the name as long as it is the default one.
    const id = old.id.startsWith(old.format) ? old.id.replace(old.format, format) : old.id
    const free = !s!.outputs.some((o, k) => k !== i && o.id === id)
    const name = { id: free ? id : old.id }
    s!.outputs[i] =
      format === 'flac'
        ? { ...name, format }
        : { ...name, format: format as 'mp3' | 'opus', bitrate: format === 'mp3' ? 192 : 128 }
  }

  const zones = Intl.supportedValuesOf('timeZone')
</script>

<h1>{t('nav.settings')}</h1>
{#if station && s}
  <form class="grid gap-5" onsubmit={save}>
    <section class="panel grid gap-4 p-4 sm:grid-cols-2">
      <h2 class="sm:col-span-2">{t('station')}</h2>
      <Field label={t('name')}>
        <input class="input" bind:value={station.name} required maxlength="60" />
      </Field>
      <Field label={t('station.slug')} hint={t('station.slug_hint')}>
        <input
          class="input font-mono"
          bind:value={station.slug}
          required
          pattern="[a-z0-9]+(-[a-z0-9]+)*"
        />
      </Field>
      <Field label={t('description')} class="sm:col-span-2">
        <input class="input" bind:value={station.description} maxlength="500" />
      </Field>
      <Field label={t('timezone')} hint={t('timezone.hint')}>
        <input
          class="input"
          bind:value={s.timezone}
          list="zones"
          placeholder={t('timezone.server')}
        />
        <datalist id="zones">
          {#each zones as z (z)}<option value={z}></option>{/each}
        </datalist>
      </Field>
      <div class="self-center">
        <Check label={t('station.enabled')} bind:checked={station.enabled} />
      </div>
    </section>

    <section class="panel grid gap-4 p-4 sm:grid-cols-2">
      <h2 class="sm:col-span-2">{t('settings.playback')}</h2>
      <Field label="{t('crossfade')}: {s.crossfade_secs} s">
        <Range min={0} max={12} step="0.5" bind:value={s.crossfade_secs} />
      </Field>
      <Field label="{t('loudness')}: {s.target_lufs} LUFS" hint={t('loudness.hint')}>
        <Range min={-30} max={-8} step="0.5" bind:value={s.target_lufs} />
      </Field>
      <Check
        label={t('harmonic.enable')}
        hint={t('harmonic.hint')}
        bind:checked={s.harmonic.enabled}
      />
      {#if s.harmonic.enabled}
        <Field
          label="{t('harmonic.tempo')}: {s.harmonic.tempo_percent} %"
          hint={t('harmonic.tempo_hint')}
        >
          <Range min={2} max={12} step="0.5" bind:value={s.harmonic.tempo_percent} />
        </Field>
      {/if}
      <div class="sm:col-span-2">
        <Check
          label={t('beat_match.enable')}
          hint={t('beat_match.hint')}
          bind:checked={s.beat_match}
        />
        {#if s.beat_match && s.crossfade_secs < 4}
          <p class="mt-2 text-sm text-warn" role="status">{t('beat_match.short')}</p>
        {/if}
      </div>
      {#if s.beat_match}
        <Field label={t('beat_match.mode')} hint={t(`beat_match.help.${s.auto_dj.beat_mode}`)}>
          <select class="input" bind:value={s.auto_dj.beat_mode}>
            <option value="conservative">{t('entry.conservative')}</option>
            <option value="smart">{t('entry.smart')}</option>
            <option value="dj">{t('entry.dj')}</option>
          </select>
        </Field>
      {/if}
      <h3 class="sm:col-span-2">{t('separation')}</h3>
      <p class="hint -mt-3 sm:col-span-2">{t('separation.hint')}</p>
      <Field label={t('separation.track')}>
        <input
          class="input"
          type="number"
          min="0"
          max="10080"
          required
          bind:value={s.separation.track_minutes}
        />
      </Field>
      <Field label={t('separation.title')} hint={t('separation.title_hint')}>
        <input
          class="input"
          type="number"
          min="0"
          max="10080"
          required
          bind:value={s.separation.title_minutes}
        />
      </Field>
      <Field label={t('separation.artist')}>
        <input
          class="input"
          type="number"
          min="0"
          max="10080"
          required
          bind:value={s.separation.artist_minutes}
        />
      </Field>
      <Field label={t('separation.album')}>
        <input
          class="input"
          type="number"
          min="0"
          max="10080"
          required
          bind:value={s.separation.album_minutes}
        />
      </Field>
      <Field label={t('separation.genre')}>
        <input
          class="input"
          type="number"
          min="0"
          max="10080"
          required
          bind:value={s.separation.genre_minutes}
        />
      </Field>
    </section>

    <AutoDjSettings {id} bind:dj={s.auto_dj} />

    <section class="panel grid gap-4 p-4">
      <h2>{t('outputs')}</h2>
      <p class="hint">{t('outputs.hint')}</p>
      {#each s.outputs as o, i (i)}
        <div class="flex flex-wrap items-end gap-2">
          <Field label={t('output.name')} class="grow basis-32">
            <input
              class="input font-mono"
              bind:value={o.id}
              required
              pattern="[a-z0-9]+(-[a-z0-9]+)*"
            />
          </Field>
          <Field label={t('output.format')} class="basis-28">
            <select
              class="input"
              value={o.format}
              onchange={(e) => setFormat(i, e.currentTarget.value)}
            >
              <option value="mp3">MP3</option>
              <option value="opus">Opus</option>
              <option value="flac">FLAC</option>
            </select>
          </Field>
          {#if o.format !== 'flac'}
            <Field label="kbit/s" class="basis-24">
              <select class="input num" bind:value={o.bitrate}>
                {#each o.format === 'mp3' ? MP3 : OPUS as b (b)}<option value={b}>
                    {b}
                  </option>{/each}
              </select>
            </Field>
          {/if}
          <button
            type="button"
            class="icon-btn"
            disabled={s.outputs.length === 1}
            aria-label="{t('remove')}: {o.id}"
            onclick={() => s.outputs.splice(i, 1)}
          >
            <Trash2 size={18} />
          </button>
        </div>
      {/each}
      <button
        type="button"
        class="btn justify-self-start"
        disabled={s.outputs.length >= 8}
        onclick={addOutput}
      >
        <Plus size={18} />{t('output.add')}
      </button>
      <Check label={t('hls')} hint={t('hls.hint')} bind:checked={s.hls} />
      <Check label={t('address.page')} hint={t('public.hint')} bind:checked={s.public_page} />
      <Check label={t('votes.enable')} hint={t('votes.hint')} bind:checked={s.ratings} />
    </section>

    <section class="panel grid gap-4 p-4">
      <h2>{t('nav.requests')}</h2>
      <Check
        label={t('requests.enable')}
        hint={t('requests.enable_hint')}
        bind:checked={s.requests.enabled}
      />
      {#if s.requests.enabled}
        <Check label={t('requests.moderated')} bind:checked={s.requests.moderated} />
        <Check
          label={t('requests.missing')}
          hint={t('requests.missing_hint')}
          bind:checked={s.requests.missing}
        />
        <div class="grid gap-4 sm:grid-cols-2">
          <Field label={t('requests.between')}>
            <input
              class="input"
              type="number"
              min="0"
              max="100"
              required
              bind:value={s.requests.songs_between}
            />
          </Field>
          <Field label={t('requests.max')}>
            <input
              class="input"
              type="number"
              min="1"
              max="1000"
              required
              bind:value={s.requests.max_pending}
            />
          </Field>
          <Field label={t('requests.device')}>
            <input
              class="input"
              type="number"
              min="1"
              max="1000"
              required
              bind:value={s.requests.per_device_hour}
            />
          </Field>
          <Field label={t('requests.ip')} hint={t('requests.ip_hint')}>
            <input
              class="input"
              type="number"
              min="1"
              max="10000"
              required
              bind:value={s.requests.per_ip_hour}
            />
          </Field>
        </div>
        <fieldset class="grid gap-1">
          <legend class="label mb-1">{t('requests.when')}</legend>
          <Windows bind:windows={s.requests.windows} empty={t('window.always')} />
        </fieldset>
      {/if}
    </section>

    <section class="panel grid gap-4 p-4">
      <h2>{t('closed')}</h2>
      <p class="hint">{t('closed.hint')}</p>
      <Windows bind:windows={s.closed} empty={t('closed.never')} />
    </section>

    <section class="panel grid gap-4 p-4">
      <h2>{t('dsp_schedule')}</h2>
      <p class="hint">{t('dsp_schedule.hint')}</p>
      {#each s.dsp_schedule as slot, i (slot)}
        <div class="grid gap-2 border-l-2 border-line pl-3">
          <div class="flex items-end gap-2">
            <Field label={t('preset')} class="grow">
              <select class="input" bind:value={slot.preset}>
                {#each presets as p (p.id)}<option value={p.id}>{presetName(p.name)}</option>{/each}
              </select>
            </Field>
            <button
              type="button"
              class="icon-btn"
              aria-label={t('remove')}
              onclick={() => s.dsp_schedule.splice(i, 1)}
            >
              <Trash2 size={18} />
            </button>
          </div>
          <Windows
            single
            bind:windows={() => [slot.window], (w) => w[0] && (slot.window = full(w[0]))}
            empty=""
          />
        </div>
      {/each}
      <button
        type="button"
        class="btn justify-self-start"
        onclick={() =>
          s.dsp_schedule.push({
            preset: 'neutral',
            window: { from: '20:00', to: '23:00', days: [], first_date: null, last_date: null },
          })}
      >
        <Plus size={18} />{t('dsp_schedule.add')}
      </button>
    </section>

    <SaveBar {changed} ondiscard={() => (station = JSON.parse(saved))} />
  </form>
  {#if live.can('admin')}
    <button type="button" class="btn btn-bad justify-self-start" onclick={remove}>
      <Trash2 size={18} />{t('station.delete')}
    </button>
  {/if}
{/if}

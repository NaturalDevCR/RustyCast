<script lang="ts">
  import { untrack } from 'svelte'
  import { api, ok, type S } from '../lib/api'
  import { draft } from '../lib/full'
  import { presetName, t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { loadMoods } from '../lib/moods'
  import { attempt } from '../lib/toast.svelte'
  import { ask } from '../ui/ask.svelte'
  import Check from '../ui/Check.svelte'
  import { enough } from '../ui/enough'
  import ColorPick from '../ui/ColorPick.svelte'
  import Dialog from '../ui/Dialog.svelte'
  import Field from '../ui/Field.svelte'
  import Range from '../ui/Range.svelte'
  import Windows from '../ui/Windows.svelte'

  let {
    station,
    playlist,
    start,
    onclose,
    onsaved,
  }: {
    station: number
    playlist?: S['Playlist']
    /** Hours for a new scheduled playlist. */
    start?: S['Window']
    onclose: () => void
    onsaved: (playlist: S['Playlist'] | null) => void
  } = $props()

  const fresh: S['PlaylistSettings'] = {
    kind: { type: 'rotation', weight: 5 },
    order: 'shuffled',
    windows: [],
    priority: 0,
    interrupt: false,
    jingle: false,
    requestable: true,
    color: '',
    preset: null,
    moods: [],
  }
  let name = $state(untrack(() => playlist?.name ?? ''))
  let enabled = $state(untrack(() => playlist?.enabled ?? true))
  let s = $state(
    untrack(() => {
      const settings = draft($state.snapshot(playlist?.settings) ?? fresh)
      if (start && !playlist) {
        settings.kind = { type: 'scheduled' }
        settings.windows = [{ first_date: null, last_date: null, ...start, days: start.days ?? [] }]
      }
      return settings
    }),
  )

  let moods = $state(untrack(() => (playlist?.settings.moods ?? []).join(', ')))
  const chosen = $derived(
    moods
      .split(',')
      .map((m) => m.trim())
      .filter(Boolean),
  )
  let library = $state.raw<string[]>([])
  attempt(async () => (library = (await loadMoods()).map((m) => m.name)))
  /** Moods of other playlists and of the library that can be added with a click. */
  const known = $derived(
    [...(live.stations.get(station)?.moods ?? []), ...library].filter(
      (m, i, all) =>
        ![...chosen, ...all.slice(0, i)].some((c) => c.toLowerCase() === m.toLowerCase()),
    ),
  )

  let presets = $state.raw<S['PresetInfo'][]>([])
  attempt(async () => (presets = await ok(api.GET('/api/v1/presets'))))

  /** Lists of other stations, whose tracks a new one can play. */
  let source = $state<number | null>(null)
  let others = $state.raw<[S['StationStatus'], S['Playlist'][]][]>([])
  if (untrack(() => !playlist))
    attempt(async () => {
      const stations = live.list.filter((x) => x.id !== station)
      others = await Promise.all(
        stations.map(async (x) => {
          const params = { path: { station: x.id } }
          const lists = await ok(api.GET('/api/v1/stations/{station}/playlists', { params }))
          return [x, lists.filter((p) => !p.source)] as [S['StationStatus'], S['Playlist'][]]
        }),
      )
    })

  const KINDS = [
    'rotation',
    'scheduled',
    'every_songs',
    'every_minutes',
    'hourly',
    'manual',
  ] as const

  function setKind(type: (typeof KINDS)[number]) {
    const kinds: Record<typeof type, S['PlaylistKind']> = {
      rotation: { type: 'rotation', weight: 5 },
      scheduled: { type: 'scheduled' },
      every_songs: { type: 'every_songs', songs: 4 },
      every_minutes: { type: 'every_minutes', minutes: 30 },
      hourly: { type: 'hourly', minute: 0 },
      manual: { type: 'manual' },
    }
    s.kind = kinds[type]
    // These are nearly always announcements.
    if (type === 'every_songs' || type === 'every_minutes' || type === 'hourly') {
      s.jingle = true
      s.requestable = false
    }
  }

  async function save(e: SubmitEvent) {
    e.preventDefault()
    const settings = { ...$state.snapshot(s), moods: chosen } as S['PlaylistSettings']
    const body = { name, enabled, settings }
    const { type } = settings.kind
    if (playlist && type !== 'manual' && !(await enough(playlist, settings.windows ?? [], type)))
      return
    await attempt(async () => {
      const path = '/api/v1/stations/{station}/playlists' as const
      const saved = playlist
        ? await ok(
            api.PUT(`${path}/{playlist}`, {
              params: { path: { station, playlist: playlist.id } },
              body,
            }),
          )
        : await ok(api.POST(path, { params: { path: { station } }, body: { ...body, source } }))
      onsaved(saved)
      onclose()
    })
  }

  async function remove() {
    if (!playlist || !(await ask(t('playlist.delete_ask', { name }), t('delete')))) return
    const params = { path: { station, playlist: playlist.id } }
    await attempt(async () => {
      await ok(api.DELETE('/api/v1/stations/{station}/playlists/{playlist}', { params }))
      onsaved(null)
      onclose()
    })
  }
</script>

<Dialog title={playlist ? playlist.name : t('playlist.new')} {onclose}>
  <form id="playlist" class="grid gap-4" onsubmit={save}>
    <Field label={t('name')}>
      <input class="input" bind:value={name} required maxlength="80" />
    </Field>
    {#if others.some(([, lists]) => lists.length)}
      <Field label={t('share.source')} hint={source ? t('share.hint') : undefined}>
        <select class="input" bind:value={source}>
          <option value={null}>{t('share.source_own')}</option>
          {#each others as [from, lists] (from.id)}
            <optgroup label={from.name}>
              {#each lists as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
            </optgroup>
          {/each}
        </select>
      </Field>
    {/if}
    <Field label={t('playlist.kind')} hint={t(`kind.${s.kind.type}.help`)}>
      <select
        class="input"
        value={s.kind.type}
        onchange={(e) => setKind(e.currentTarget.value as (typeof KINDS)[number])}
      >
        {#each KINDS as k (k)}<option value={k}>{t(`kind.${k}`)}</option>{/each}
      </select>
    </Field>
    {#if s.kind.type === 'rotation'}
      <Field label="{t('playlist.weight')}: {s.kind.weight}" hint={t('playlist.weight_hint')}>
        <Range min={1} max={25} bind:value={s.kind.weight} />
      </Field>
    {:else if s.kind.type === 'every_songs'}
      <Field label={t('kind.songs')}>
        <input class="input" type="number" min="1" max="1000" required bind:value={s.kind.songs} />
      </Field>
    {:else if s.kind.type === 'every_minutes'}
      <Field label={t('kind.minutes')}>
        <input
          class="input"
          type="number"
          min="1"
          max="1440"
          required
          bind:value={s.kind.minutes}
        />
      </Field>
    {:else if s.kind.type === 'hourly'}
      <Field label={t('kind.minute')}>
        <input class="input" type="number" min="0" max="59" required bind:value={s.kind.minute} />
      </Field>
    {/if}
    <Field label={t('playlist.order')}>
      <select class="input" bind:value={s.order}>
        <option value="shuffled">{t('order.shuffled')}</option>
        <option value="weighted">{t('order.weighted')}</option>
        <option value="sequential">{t('order.sequential')}</option>
      </select>
    </Field>
    <Field label={t('nav.sound')} hint={t('playlist.sound_hint')}>
      <select class="input" bind:value={s.preset}>
        <option value={null}>{t('playlist.sound_station')}</option>
        {#each presets as p (p.id)}<option value={p.id}>{presetName(p.name)}</option>{/each}
      </select>
    </Field>
    <div class="grid gap-1.5">
      <Field label={t('moods')} hint={t('playlist.moods_hint')}>
        <input class="input" bind:value={moods} />
      </Field>
      {#if known.length}
        <div class="flex flex-wrap gap-1">
          {#each known as mood (mood)}
            <button
              type="button"
              class="tag hover:text-ink"
              onclick={() => (moods = [...chosen, mood].join(', '))}
              aria-label={t('playlist.moods_add', { name: mood })}
            >
              + {mood}
            </button>
          {/each}
        </div>
      {/if}
    </div>
    {#if s.kind.type !== 'manual'}
      <fieldset class="grid gap-1">
        <legend class="label mb-1">{t('playlist.when')}</legend>
        <Windows bind:windows={s.windows} empty={t('window.always')} />
      </fieldset>
    {/if}
    <div>
      <Check label={t('enabled')} bind:checked={enabled} />
      <Check
        label={t('playlist.jingle')}
        hint={t('playlist.jingle_hint')}
        bind:checked={s.jingle}
      />
      <Check label={t('playlist.requestable')} bind:checked={s.requestable} />
      <Check
        label={t('playlist.interrupt')}
        hint={t('playlist.interrupt_hint')}
        bind:checked={s.interrupt}
      />
    </div>
    <Field label={t('priority')} hint={t('priority.hint')}>
      <input class="input" type="number" min="-100" max="100" required bind:value={s.priority} />
    </Field>
    <ColorPick bind:color={s.color} />
  </form>
  {#snippet footer()}
    {#if playlist}
      <button class="btn btn-bad mr-auto" onclick={remove}>{t('delete')}</button>
    {/if}
    <button class="btn btn-primary" form="playlist">{t('save')}</button>
  {/snippet}
</Dialog>

<script lang="ts" module>
  import type { S as Schema } from '../../lib/api'

  /** What downloads and splits have in common. */
  type Common = Pick<
    Required<Schema['DownloadOptions']>,
    'format' | 'quality' | 'folder' | 'playlist' | 'name'
  > & { subfolder?: boolean }
</script>

<script lang="ts" generics="T extends Common">
  import { api, ok, type S } from '../../lib/api'
  import { t } from '../../lib/i18n.svelte'
  import { live } from '../../lib/live.svelte'
  import { attempt } from '../../lib/toast.svelte'
  import Check from '../../ui/Check.svelte'
  import Field from '../../ui/Field.svelte'
  import NamePattern from '../../ui/NamePattern.svelte'

  let {
    options = $bindable(),
    list,
    numbered = true,
    placed = true,
    onpiece,
  }: {
    options: T
    /** These songs are an album or a playlist. */
    list: boolean
    /** The songs have an order that can be part of their names. */
    numbered?: boolean
    /** Whether folder and playlist can be chosen. */
    placed?: boolean
    /** A button has changed the format of names. */
    onpiece?: () => void
  } = $props()

  const FORMATS: S['DownloadFormat'][] = ['original', 'mp3', 'm4a', 'opus', 'ogg', 'flac']
  const QUALITIES = [128, 192, 256, 320]
  const id = $props.id()

  let folders = $state.raw<string[]>([])
  let playlists = $state.raw<[S['StationStatus'], S['Playlist'][]][] | null>(null)
  /** It was deleted, or belongs to a station of somebody else. */
  const lost = $derived(
    !!playlists &&
      options.playlist != null &&
      !playlists.some(([, own]) => own.some((p) => p.id === options.playlist)),
  )
  attempt(async () => {
    folders = (await ok(api.GET('/api/v1/folders'))).map((f) => f.path).filter(Boolean)
  })
  attempt(async () => {
    playlists = await Promise.all(
      live.list.map(async (s) => {
        const params = { path: { station: s.id } }
        const own = await ok(api.GET('/api/v1/stations/{station}/playlists', { params }))
        // The tracks of a shared list are changed at its origin.
        return [s, own.filter((p) => !p.source)] as [S['StationStatus'], S['Playlist'][]]
      }),
    )
  })
</script>

<div class="grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
  <Field label={t('downloads.format')} hint={t(`downloads.format.${options.format}.help`)}>
    <select class="input" bind:value={options.format}>
      {#each FORMATS as f (f)}<option value={f}>{t(`downloads.format.${f}`)}</option>{/each}
    </select>
  </Field>
  {#if options.format !== 'original' && options.format !== 'flac'}
    <Field label={t('downloads.quality')}>
      <select class="input" bind:value={options.quality}>
        {#each QUALITIES as q (q)}<option value={q}>{q} kbps</option>{/each}
      </select>
    </Field>
  {/if}
  {#if placed}
    <Field label={t('downloads.folder')} hint={t('downloads.folder.help')}>
      <input
        class="input"
        list="{id}-folders"
        bind:value={options.folder}
        placeholder={t('library.root')}
        autocomplete="off"
        maxlength="500"
      />
      <datalist id="{id}-folders">
        {#each folders as f (f)}<option value={f}></option>{/each}
      </datalist>
    </Field>
  {/if}
  {#if placed && (lost || playlists?.some(([, own]) => own.length))}
    <Field label={t('downloads.playlist')}>
      <select class="input" bind:value={options.playlist}>
        <option value={null}>{t('downloads.playlist.none')}</option>
        {#if lost}
          <option value={options.playlist}>{t('downloads.playlist.lost')}</option>
        {/if}
        {#each playlists ?? [] as [station, own] (station.id)}
          {#if own.length}
            <optgroup label={station.name}>
              {#each own as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
            </optgroup>
          {/if}
        {/each}
      </select>
    </Field>
  {/if}
</div>
<NamePattern bind:value={options.name} {numbered} {onpiece} />
{#if list}
  <Check
    label={t('downloads.subfolder')}
    bind:checked={() => !!options.subfolder, (own) => (options.subfolder = own)}
  />
{/if}

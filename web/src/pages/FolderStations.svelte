<script lang="ts">
  import { untrack } from 'svelte'
  import { api, ok } from '../lib/api'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { attempt } from '../lib/toast.svelte'
  import { leaf } from '../lib/tree'
  import Dialog from '../ui/Dialog.svelte'

  let {
    path,
    stations,
    onclose,
    onsaved,
  }: {
    path: string
    stations: number[] | null
    onclose: () => void
    onsaved: () => Promise<void>
  } = $props()

  let some = $state(untrack(() => !!stations))
  let chosen = $state(untrack(() => stations ?? []))

  async function save(e: SubmitEvent) {
    e.preventDefault()
    await attempt(async () => {
      const body = { path, stations: some ? $state.snapshot(chosen) : null }
      await ok(api.PUT('/api/v1/folders/stations', { body }))
      await onsaved()
      onclose()
    }, t('saved'))
  }
</script>

<Dialog title={leaf(path)} {onclose}>
  <form id="limit" class="grid gap-3" onsubmit={save}>
    <p class="hint">{t('folder.stations_hint')}</p>
    <label class="flex min-h-10 items-center gap-3">
      <input type="radio" bind:group={some} value={false} />{t('folder.shared')}
    </label>
    <label class="flex min-h-10 items-center gap-3">
      <input type="radio" bind:group={some} value={true} />{t('folder.limited')}
    </label>
    {#if some}
      <ul class="grid gap-1 pl-7">
        {#each live.list as s (s.id)}
          <li>
            <label class="flex min-h-9 items-center gap-3">
              <input type="checkbox" bind:group={chosen} value={s.id} />{s.name}
            </label>
          </li>
        {/each}
      </ul>
    {/if}
  </form>
  {#snippet footer()}
    <button class="btn btn-primary" form="limit" disabled={some && !chosen.length}>
      {t('save')}
    </button>
  {/snippet}
</Dialog>

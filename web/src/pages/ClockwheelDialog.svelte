<script lang="ts">
  import { ArrowDown, ArrowUp, Plus, Trash2 } from '@lucide/svelte'
  import { untrack } from 'svelte'
  import { api, ok, type S } from '../lib/api'
  import { draft } from '../lib/full'
  import { t } from '../lib/i18n.svelte'
  import { attempt } from '../lib/toast.svelte'
  import { ask } from '../ui/ask.svelte'
  import Check from '../ui/Check.svelte'
  import ColorPick from '../ui/ColorPick.svelte'
  import Dialog from '../ui/Dialog.svelte'
  import Field from '../ui/Field.svelte'
  import Windows from '../ui/Windows.svelte'

  let {
    station,
    wheel,
    playlists,
    onclose,
    onsaved,
  }: {
    station: number
    wheel?: S['Clockwheel']
    playlists: S['Playlist'][]
    onclose: () => void
    onsaved: () => void
  } = $props()

  const fresh: S['ClockwheelSettings'] = {
    steps: [],
    windows: [],
    priority: 0,
    interrupt: false,
    color: '',
  }
  let name = $state(untrack(() => wheel?.name ?? ''))
  let enabled = $state(untrack(() => wheel?.enabled ?? true))
  let s = $state(untrack(() => draft($state.snapshot(wheel?.settings) ?? fresh)))

  function move(i: number, by: number) {
    const [step] = s.steps.splice(i, 1)
    s.steps.splice(i + by, 0, step!)
  }

  async function save(e: SubmitEvent) {
    e.preventDefault()
    const body = { name, enabled, settings: $state.snapshot(s) as S['ClockwheelSettings'] }
    await attempt(async () => {
      const path = '/api/v1/stations/{station}/clockwheels' as const
      if (wheel) {
        const params = { path: { station, clockwheel: wheel.id } }
        await ok(api.PUT(`${path}/{clockwheel}`, { params, body }))
      } else await ok(api.POST(path, { params: { path: { station } }, body }))
      onsaved()
      onclose()
    })
  }

  async function remove() {
    if (!wheel || !(await ask(t('clockwheel.delete_ask', { name }), t('delete')))) return
    const params = { path: { station, clockwheel: wheel.id } }
    await attempt(async () => {
      await ok(api.DELETE('/api/v1/stations/{station}/clockwheels/{clockwheel}', { params }))
      onsaved()
      onclose()
    })
  }
</script>

<Dialog title={wheel ? wheel.name : t('clockwheel.new')} {onclose}>
  <form id="clockwheel" class="grid gap-4" onsubmit={save}>
    <p class="hint">{t('clockwheel.help')}</p>
    <Field label={t('name')}>
      <input class="input" bind:value={name} required maxlength="80" />
    </Field>
    <fieldset class="grid gap-2">
      <legend class="label mb-1">{t('clockwheel.steps')}</legend>
      <ol class="grid gap-2">
        {#each s.steps as step, i (step)}
          <li class="flex items-center gap-1">
            <input
              class="input num w-16!"
              type="number"
              min="1"
              max="100"
              required
              bind:value={step.count}
              aria-label={t('clockwheel.count')}
            />
            <select
              class="input"
              aria-label={t('clockwheel.source')}
              value={step.type === 'playlist' ? step.playlist : 0}
              onchange={(e) => {
                const playlist = Number(e.currentTarget.value)
                s.steps[i] = playlist
                  ? { type: 'playlist', playlist, count: step.count }
                  : { type: 'requests', count: step.count }
              }}
            >
              {#each playlists as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
              <option value={0}>{t('nav.requests')}</option>
            </select>
            <button
              type="button"
              class="icon-btn"
              disabled={i === 0}
              aria-label={t('up')}
              onclick={() => move(i, -1)}
            >
              <ArrowUp size={18} />
            </button>
            <button
              type="button"
              class="icon-btn"
              disabled={i === s.steps.length - 1}
              aria-label={t('down')}
              onclick={() => move(i, 1)}
            >
              <ArrowDown size={18} />
            </button>
            <button
              type="button"
              class="icon-btn"
              aria-label={t('remove')}
              onclick={() => s.steps.splice(i, 1)}
            >
              <Trash2 size={18} />
            </button>
          </li>
        {/each}
      </ol>
      <button
        type="button"
        class="btn justify-self-start"
        disabled={!playlists.length}
        onclick={() => s.steps.push({ type: 'playlist', playlist: playlists[0]!.id, count: 1 })}
      >
        <Plus size={18} />{t('clockwheel.add')}
      </button>
    </fieldset>
    <fieldset class="grid gap-1">
      <legend class="label mb-1">{t('playlist.when')}</legend>
      <Windows bind:windows={s.windows} empty={t('window.always')} />
    </fieldset>
    <div>
      <Check label={t('enabled')} bind:checked={enabled} />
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
    {#if wheel}
      <button class="btn btn-bad mr-auto" onclick={remove}>{t('delete')}</button>
    {/if}
    <button class="btn btn-primary" form="clockwheel" disabled={!s.steps.length}>
      {t('save')}
    </button>
  {/snippet}
</Dialog>

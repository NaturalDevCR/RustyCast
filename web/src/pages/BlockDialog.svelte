<script lang="ts">
  import { TriangleAlert } from '@lucide/svelte'
  import { untrack } from 'svelte'
  import type { S } from '../lib/api'
  import { span } from '../lib/format'
  import { t } from '../lib/i18n.svelte'
  import type { Item } from '../ui/Calendar.svelte'
  import Dialog from '../ui/Dialog.svelte'
  import Field from '../ui/Field.svelte'
  import Windows from '../ui/Windows.svelte'

  /** Hours of a playlist in the calendar: what dragging does, for keyboards and fingers. */
  let {
    current,
    window: hours,
    lists,
    onclose,
    onsave,
    about,
    onremove,
    onedit,
    onnew,
  }: {
    /** The playlist that has the hours now, or null for new ones. */
    current: string | null
    window: S['Window']
    lists: { name: string; items: Item[] }[]
    onclose: () => void
    /** Tells whether it is going to be saved. */
    onsave: (key: string, window: S['Window']) => Promise<boolean>
    /** How long a playlist lasts, and a warning if that is too short for the hours. */
    about: (
      key: string,
      window: S['Window'],
    ) => { seconds: number; warning: string | null | 0 } | null
    onremove: () => void
    onedit: (key: string) => void
    onnew: (window: S['Window']) => void
  } = $props()

  let window = $state(
    untrack(() => ({ first_date: null, last_date: null, ...$state.snapshot(hours) })),
  )
  let key = $state(untrack(() => current ?? lists[0]?.items[0]?.key ?? 'new'))

  const facts = $derived(
    key !== 'new' && window.from && window.to ? about(key, window as S['Window']) : null,
  )

  async function save(e: SubmitEvent) {
    e.preventDefault()
    const w = $state.snapshot(window) as S['Window']
    if (key === 'new') onnew(w)
    else if (!(await onsave(key, w))) return
    onclose()
  }
</script>

<Dialog title={t(current ? 'schedule.hours' : 'schedule.add')} {onclose}>
  <form id="block" class="grid gap-4" onsubmit={save}>
    <Field
      label={t('schedule.list')}
      hint={facts ? t('schedule.lasts', { time: span(facts.seconds) }) : undefined}
    >
      <select class="input" bind:value={key}>
        {#each lists as group (group.name)}
          <optgroup label={group.name}>
            {#each group.items as item (item.key)}<option value={item.key}>
                {item.name}
              </option>{/each}
          </optgroup>
        {/each}
        {#if !current}<option value="new">{t('playlist.new')}…</option>{/if}
      </select>
    </Field>
    <Windows
      single
      bind:windows={() => [window], (w) => w[0] && Object.assign(window, w[0])}
      empty=""
    />
    {#if facts?.warning}
      <p class="flex items-center gap-2 text-sm text-warn" role="status">
        <TriangleAlert size={16} class="shrink-0" />{facts.warning}
      </p>
    {/if}
  </form>
  {#snippet footer()}
    {#if current}
      <button
        class="btn btn-bad mr-auto"
        onclick={() => {
          onremove()
          onclose()
        }}
      >
        {t('delete')}
      </button>
      <button
        class="btn"
        onclick={() => {
          onclose()
          onedit(current)
        }}
      >
        {t('schedule.edit_list')}
      </button>
    {/if}
    <button class="btn btn-primary" form="block">{t('save')}</button>
  {/snippet}
</Dialog>

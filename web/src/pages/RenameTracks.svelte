<script lang="ts">
  import { onDestroy } from 'svelte'
  import { api, ApiError, ok, type S } from '../lib/api'
  import { errorText, serverText, t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { USUAL } from '../lib/names'
  import { attempt } from '../lib/toast.svelte'
  import { leaf } from '../lib/tree'
  import Dialog from '../ui/Dialog.svelte'
  import Field from '../ui/Field.svelte'
  import NamePattern from '../ui/NamePattern.svelte'

  let {
    tracks,
    onclose,
    ondone,
  }: {
    /** In the order of their numbers. */
    tracks: number[]
    onclose: () => void
    /** `closed` if the dialog was left before the answer came. */
    ondone: (names: S['NewName'][], closed: boolean) => void
  } = $props()

  /** More rows help nobody. */
  const SHOWN = 200
  const id = $props.id()
  let pattern = $state(USUAL)
  let first = $state<number | null>(1)
  let names = $state.raw<S['NewName'][]>([])
  let problem = $state('')
  let sending = $state(false)
  const changed = $derived(names.filter((n) => !n.problem && n.from !== n.to).length)
  /** Those with a problem first, and never cut off. */
  const failed = $derived(names.filter((n) => n.problem))
  const rows = $derived(
    [...failed, ...names.filter((n) => !n.problem)].slice(0, Math.max(SHOWN, failed.length)),
  )
  /** What the names depend on, and what the shown ones were made for. */
  const wanted = $derived(JSON.stringify([tracks, pattern, first, live.libraryVersion]))
  let shown = $state('')
  /** Nothing is applied that has not been seen. */
  const ready = $derived(shown === wanted && changed > 0 && !sending)

  let closed = false
  onDestroy(() => (closed = true))

  function send(dry_run: boolean) {
    // The field says what is wrong with a number. The server gets the nearest one that it takes.
    const number = Math.min(99999, Math.max(0, Math.round(first ?? 1)))
    const body = { tracks, pattern, first: number, dry_run }
    return ok(api.POST('/api/v1/tracks/names', { body }))
  }

  let run = 0
  $effect(() => {
    // While the files are renamed, the library changes because of this dialog.
    if (sending) return
    const asked = wanted
    const mine = ++run
    const timer = setTimeout(async () => {
      try {
        const answer = await send(true)
        if (mine === run) [names, problem, shown] = [answer, '', asked]
      } catch (e) {
        const text = e instanceof ApiError ? errorText(e) : t('error.unknown')
        if (mine === run) [names, problem] = [[], text]
      }
    }, 250)
    return () => clearTimeout(timer)
  })

  async function save(e: SubmitEvent) {
    e.preventDefault()
    if (!ready) return
    sending = true
    let done: S['NewName'][] = []
    const worked = await attempt(async () => (done = await send(false)))
    sending = false
    if (!worked) return
    ondone(done, closed)
    // Closing again would close what has been opened since.
    if (!closed) onclose()
  }
</script>

<Dialog title={t('rename')} {onclose} wide>
  <form id="{id}-form" class="grid gap-4" onsubmit={save}>
    <NamePattern bind:value={pattern} />
    {#if pattern.includes('{n}')}
      <Field label={t('names.first')} class="w-40">
        <input class="input" type="number" min="0" max="99999" step="1" bind:value={first} />
      </Field>
    {/if}
    <!-- Always there: screen readers miss what appears together with its text. -->
    <p class="text-sm text-bad empty:sr-only" role="status">{problem}</p>
    {#if !problem}
      <div class="overflow-x-auto">
        <table class="w-full text-left text-sm">
          <thead>
            <tr>
              <th class="label py-1 pr-4">{t('names.old')}</th>
              <th class="label py-1">{t('names.new')}</th>
            </tr>
          </thead>
          <tbody>
            {#each rows as n (n.track)}
              <tr class="border-t border-line align-top">
                <td class="py-1 pr-4 wrap-anywhere text-soft">{leaf(n.from)}</td>
                <td class="py-1 wrap-anywhere">
                  {#if n.problem}
                    <span class="text-bad">{serverText(n.problem)}</span>
                  {:else}
                    {leaf(n.to)}
                  {/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
        {#if names.length > rows.length}
          <p class="hint">{t('names.more', { n: names.length - rows.length })}</p>
        {/if}
      </div>
    {/if}
  </form>
  {#snippet footer()}
    <button class="btn btn-primary" form="{id}-form" aria-disabled={!ready}>
      {t('names.apply', { n: changed })}
    </button>
  {/snippet}
</Dialog>

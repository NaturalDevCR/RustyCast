<script lang="ts">
  import { Upload } from '@lucide/svelte'
  import { onDestroy } from 'svelte'
  import { api, ApiError, ok, type S } from '../lib/api'
  import { errorText, serverText, t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { attempt, toasts } from '../lib/toast.svelte'
  import Check from '../ui/Check.svelte'
  import Dialog from '../ui/Dialog.svelte'

  let { onclose, ondone }: { onclose: () => void; ondone: () => void } = $props()

  const SHOWN = 300
  const ORDER: Record<S['CommentImportAction'], number> = {
    invalid: 0,
    protected: 1,
    overwrite: 2,
    create: 3,
    unchanged: 4,
  }
  const id = $props.id()
  let fileName = $state('')
  let csv = $state('')
  let overwrite = $state(false)
  let skipInvalid = $state(false)
  let report = $state.raw<S['CommentImportReport'] | null>(null)
  let problem = $state('')
  let sending = $state(false)
  let shown = $state('')
  const wanted = $derived(
    csv ? JSON.stringify([csv, overwrite, skipInvalid, live.libraryVersion]) : '',
  )
  const ready = $derived(
    !!report &&
      shown === wanted &&
      report.changed > 0 &&
      (report.invalid === 0 || skipInvalid) &&
      !sending,
  )
  const rows = $derived.by(() => {
    if (!report) return []
    const sorted = [...report.rows].sort(
      (a, b) => ORDER[a.action] - ORDER[b.action] || a.row - b.row,
    )
    const important = sorted.filter(
      (r) => r.action === 'invalid' || r.action === 'protected',
    ).length
    return sorted.slice(0, Math.max(SHOWN, important))
  })

  let closed = false
  onDestroy(() => (closed = true))

  async function pick(input: HTMLInputElement) {
    const file = input.files?.[0]
    input.value = ''
    if (!file) return
    fileName = file.name
    skipInvalid = false
    csv = await file.text()
  }

  function send(dry_run: boolean) {
    return ok(
      api.POST('/api/v1/tracks/comments', {
        body: { csv, dry_run, overwrite, skip_invalid: skipInvalid },
      }),
    )
  }

  let run = 0
  $effect(() => {
    if (!wanted || sending) return
    const asked = wanted
    const mine = ++run
    const timer = setTimeout(async () => {
      try {
        const next = await send(true)
        if (mine === run) [report, problem, shown] = [next, '', asked]
      } catch (e) {
        const text = e instanceof ApiError ? errorText(e) : t('error.unknown')
        if (mine === run) [report, problem, shown] = [null, text, '']
      }
    }, 150)
    return () => clearTimeout(timer)
  })

  async function save(e: SubmitEvent) {
    e.preventDefault()
    if (!ready) return
    sending = true
    let changed = 0
    const worked = await attempt(async () => {
      changed = (await send(false)).changed
    })
    sending = false
    if (!worked) return
    toasts.show(t('comments.done', { n: changed }))
    ondone()
    if (!closed) onclose()
  }

  const badge = (action: S['CommentImportAction']) => {
    if (action === 'invalid') return 'bg-bad-soft text-bad'
    if (action === 'protected' || action === 'overwrite') return 'bg-warn-soft text-warn'
    if (action === 'create') return 'bg-accent-soft text-accent'
    return ''
  }
</script>

<Dialog title={t('comments.import')} {onclose} wide>
  <form id="{id}-form" class="grid gap-4" onsubmit={save}>
    <p class="hint">{t('comments.help')}</p>
    <div class="flex flex-wrap items-center gap-3">
      <label class="btn focus-within:outline-2 focus-within:outline-accent">
        <Upload size={18} aria-hidden="true" />{t('comments.file')}
        <input
          type="file"
          accept=".csv,text/csv"
          class="sr-only"
          onchange={(e) => pick(e.currentTarget)}
        />
      </label>
      {#if fileName}<span class="hint truncate">{fileName}</span>{/if}
    </div>
    <Check
      label={t('comments.overwrite')}
      hint={t('comments.overwrite_hint')}
      bind:checked={overwrite}
    />
    {#if report && report.invalid > 0}
      <Check label={t('comments.skip_invalid')} bind:checked={skipInvalid} />
    {/if}
    <p class="text-sm {problem ? 'text-bad' : 'hint'} empty:sr-only" role="status">
      {#if problem}
        {problem}
      {:else if report}
        {t('comments.summary', {
          total: report.total,
          changed: report.changed,
          protected: report.protected,
          unchanged: report.unchanged,
          invalid: report.invalid,
        })}
      {/if}
    </p>
    {#if report}
      <div class="overflow-x-auto">
        <table class="table text-sm">
          <thead>
            <tr>
              <th scope="col" class="w-16">ID</th>
              <th scope="col">{t('track')}</th>
              <th scope="col">{t('track.comment')}</th>
              <th scope="col" class="w-40"></th>
            </tr>
          </thead>
          <tbody>
            {#each rows as r (r.row)}
              <tr class="align-top">
                <td class="num whitespace-nowrap text-soft">
                  {r.track ? `#${r.track}` : `L${r.row}`}
                </td>
                <td class="min-w-44">
                  <span class="block font-medium">{r.title || '–'}</span>
                  <span class="hint block">{r.artist || '–'}</span>
                </td>
                <td class="min-w-56 wrap-anywhere">
                  {#if r.comment}<span>{r.comment}</span>{:else}<span class="text-soft">
                      –
                    </span>{/if}
                  {#if r.existing_comment && r.action !== 'unchanged'}
                    <span class="hint mt-1 block">
                      {t('comments.current', { comment: r.existing_comment })}
                    </span>
                  {/if}
                </td>
                <td>
                  <span class="tag {badge(r.action)}">{t(`comments.state.${r.action}`)}</span>
                  {#if r.problem}
                    <span class="mt-1 block text-xs text-bad">{serverText(r.problem)}</span>
                  {/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
        {#if report.rows.length > rows.length}
          <p class="hint mt-2">{t('names.more', { n: report.rows.length - rows.length })}</p>
        {/if}
      </div>
    {/if}
  </form>
  {#snippet footer()}
    <button class="btn btn-primary" form="{id}-form" aria-disabled={!ready}>
      {t('comments.apply', { n: report?.changed ?? 0 })}
    </button>
  {/snippet}
</Dialog>

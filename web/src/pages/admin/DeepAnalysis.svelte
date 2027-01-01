<script lang="ts">
  import { tick } from 'svelte'
  import { api, ok, type S } from '../../lib/api'
  import { DeepWatch } from '../../lib/deep.svelte'
  import { bytes } from '../../lib/format'
  import { errorText, has, lang, t } from '../../lib/i18n.svelte'
  import { spanish } from '../../lib/messages'
  import { attempt, toasts } from '../../lib/toast.svelte'
  import { ask } from '../../ui/ask.svelte'
  import DeepCurrent from '../DeepCurrent.svelte'
  import Field from '../../ui/Field.svelte'

  const path = '/api/v1/modules/deep'
  const hours = Array.from({ length: 24 }, (_, i) => i)
  const switches = ['enabled', 'automatic'] as const
  const schedule = ['start_hour', 'end_hour'] as const
  let sending = $state(false)
  const watch = new DeepWatch((signal) => (sending ? null : ok(api.GET(path, { signal }))))
  const status = $derived(watch.data)
  const busy = $derived(sending || !!status?.stage || !!watch.error)
  const working = $derived(busy || status?.running != null)
  const present = $derived(status?.installed || status?.external)
  const stage = $derived(`deep.stage.${status?.stage}`)
  const pause = $derived(`deep.pause.${status?.paused}`)

  // Polling can change the queue and the settings while someone edits the form.
  let edits = $state.raw<Partial<S['DeepSettings']>>({})
  const settings = $derived(status && { ...status.settings, ...edits })
  const ruleFields = ['folders', 'files', 'artists', 'genres'] as const
  const limits = ['min_seconds', 'max_seconds'] as const
  const examples = {
    folders: 'Spots\nRadio/IDs',
    files: '*.wav\n*jingle*\nRadio/intro.mp3',
    artists: 'Radio*',
    genres: 'Podcast\nSpoken word',
  }
  const exclusions = $derived(
    settings?.exclusions ?? {
      folders: '',
      files: '',
      artists: '',
      genres: '',
      min_seconds: 30,
      max_seconds: 600,
    },
  )
  const valid = $derived(
    limits.every((key) => Number.isInteger(exclusions[key])) &&
      exclusions.min_seconds >= 30 &&
      exclusions.max_seconds <= 600 &&
      exclusions.min_seconds <= exclusions.max_seconds,
  )
  let folders = $state.raw<string[]>([])
  function loadFolders(open: boolean) {
    if (!open) return
    void attempt(async () => {
      folders = (await ok(api.GET('/api/v1/folders')))
        .map((f) => f.path)
        .filter((path) => path && !/[\r\n]/.test(path))
    })
  }
  function addFolder(select: HTMLSelectElement) {
    const next = select.value
    select.value = ''
    if (!next || exclusions.folders.split('\n').some((line) => line.trim() === next)) return
    edit({
      exclusions: {
        ...exclusions,
        folders: [exclusions.folders.trimEnd(), next].filter(Boolean).join('\n'),
      },
    })
  }
  const dirty = $derived(Object.keys(edits).length > 0)
  const edit = (part: Partial<S['DeepSettings']>) => (edits = { ...edits, ...part })
  async function change(part: Partial<S['DeepSettings']>, save = false) {
    if (!status || busy) return
    sending = true
    const body = { ...status.settings, ...part }
    await attempt(async () => {
      watch.data = await ok(api.PATCH(path, { body }))
      if (save) edits = {}
    }, t('saved'))
    sending = false
  }

  type Action = S['DeepCommand']['action']
  let started = $state<Action>()
  let heading: HTMLHeadingElement
  async function act(action: Action) {
    if (busy || (action !== 'clear' && working)) return
    const question = `deep.confirm.${action}`
    if (has(question)) {
      const opener = document.activeElement as HTMLElement | null
      const yes = await ask(t(question), t(`deep.${action}`))
      await tick()
      opener?.focus()
      if (!yes) return
      if (busy || (action !== 'clear' && working)) return toasts.show(t('error.module_busy'), true)
    }
    sending = true
    await attempt(async () => {
      watch.data = await ok(api.POST(path, { body: { action } }))
      started = action
    })
    sending = false
  }
  $effect(() => {
    if (status && !status.stage && started) {
      if (!status.problem || started === 'clear') toasts.show(t(`deep.done.${started}`))
      started = undefined
    }
    if (!present) edits = {}
  })
  // The install and uninstall buttons disappear after a successful job.
  $effect.pre(() => {
    void present
    const before = document.activeElement
    tick().then(() => {
      if (before && !before.isConnected && document.activeElement === document.body)
        heading?.focus()
    })
  })
</script>

<section class="panel grid gap-4 p-4" aria-label={t('deep.title')}>
  <div class="flex flex-wrap items-start justify-between gap-3">
    <div class="grid gap-1">
      <div class="flex flex-wrap items-center gap-2">
        <h2 tabindex="-1" bind:this={heading}>{t('deep.title')}</h2>
        {#if status}
          <span class="tag" role="status">
            {t(status.ready ? 'deep.ready' : present ? 'deep.installed' : 'deep.absent')}
          </span>
          {#if status.version}<span class="num hint break-all">{status.version}</span>{/if}
        {/if}
      </div>
      <p class="hint max-w-prose">{t('deep.help')}</p>
    </div>
    {#if status?.supported && !present}
      <button class="btn btn-primary" aria-disabled={working} onclick={() => act('install')}>
        {t('deep.install')}
      </button>
    {/if}
  </div>

  {#if watch.error}
    <div class="flex flex-wrap items-center gap-2">
      <p class="text-bad" role="alert">{errorText(watch.error)}</p>
      <button class="btn" onclick={() => watch.refresh()}>{t('retry')}</button>
    </div>
  {:else if !status}
    <p class="hint" role="status">{t('deep.stage.checking')}</p>
  {/if}
  {#if status && settings}
    {#if status.external}
      <p class="hint">{t('deep.external')}</p>
    {:else if !status.supported}
      <p class="hint">{t('deep.unsupported')}</p>
    {/if}
    {#if status.supported || present}
      <div class="grid gap-1">
        <p class="num flex flex-wrap gap-x-4 gap-y-1 text-sm">
          <span>{t('deep.cpus', { n: status.cpus })}</span>
          <span>{t('deep.memory', { n: bytes(status.memory) })}</span>
          <span>{t('deep.disk', { n: bytes(status.disk) })}</span>
        </p>
        <p class="hint">{t('deep.hardware')}</p>
      </div>
    {/if}
    {#if present}
      <div class="flex flex-wrap gap-2">
        <button class="btn" aria-disabled={working} onclick={() => act('test')}>
          {t('deep.test')}
        </button>
        {#if !status.external}
          {#if status.supported}
            <button class="btn" aria-disabled={working} onclick={() => act('update')}>
              {t('deep.update')}
            </button>
            <button class="btn" aria-disabled={working} onclick={() => act('repair')}>
              {t('deep.repair')}
            </button>
          {/if}
          <button class="btn btn-bad" aria-disabled={working} onclick={() => act('uninstall')}>
            {t('deep.uninstall')}
          </button>
        {/if}
      </div>
    {/if}
    {#if present}
      <p class="hint max-w-prose">{t('deep.probe')}</p>
      {#if status.benchmark && status.benchmark.seconds > 0}
        {const b = $derived(status.benchmark)}
        <div
          class="flex flex-wrap items-center gap-3 rounded-lg border border-line bg-raised/50 p-3"
        >
          <strong class="num text-2xl text-accent">{(31 / b.seconds).toFixed(2)}×</strong>
          <div class="grid gap-1 text-sm">
            <strong>{t('deep.speed')}</strong>
            <span class="num hint">
              {t('deep.speeds', {
                s: b.seconds.toFixed(1),
                v: b.separation.toFixed(1),
                a: b.structure.toFixed(1),
              })}
            </span>
          </div>
          <span class="tag ml-auto">
            {b.device.toUpperCase()} · {t('deep.job_threads', { n: b.threads })}
          </span>
        </div>
      {/if}
    {/if}
    {#if status.stage}
      {const label = $derived(has(stage) ? t(stage) : t('module.working'))}
      <div class="grid gap-2">
        <div class="flex justify-between gap-2">
          <p role="status">{label}</p>
          <span class="num hint">{status.progress} %</span>
        </div>
        <progress max="100" value={status.progress} aria-label={label}></progress>
      </div>
    {/if}
    {#if status.problem}
      {const translated = $derived(lang.code === 'es' && spanish(status.problem))}
      <div class="grid gap-1 rounded-lg bg-bad-soft px-3 py-2 text-sm" role="alert">
        <strong>{t('deep.problem')}</strong>
        <p class="break-words" lang={translated ? 'es' : 'en'}>{translated || status.problem}</p>
      </div>
    {/if}
    {#if status.logs.length}
      <details>
        <summary class="hint cursor-pointer">{t('deep.logs')}</summary>
        <pre
          class="mt-2 max-h-60 overflow-auto rounded-lg bg-raised p-3 text-xs break-all whitespace-pre-wrap"
          lang="en">{status.logs.join('\n')}</pre>
      </details>
    {/if}
    {#if present}
      <div class="grid gap-3 border-t border-line pt-3">
        <div class="flex flex-wrap gap-x-6 gap-y-2">
          {#each switches as key (key)}
            <label class="flex min-h-10 items-center gap-3">
              <input
                type="checkbox"
                class="switch"
                checked={settings[key]}
                disabled={sending}
                onchange={(e) => edit({ [key]: e.currentTarget.checked })}
              />
              {t(`deep.${key}`)}
            </label>
          {/each}
        </div>
        {const gpu = $derived(status.external && (settings.gpu ?? false))}
        {const small = $derived(settings.separator === 'small')}
        <div class="grid gap-3 rounded-lg border border-line p-3">
          <div class="flex flex-wrap items-end gap-3">
            <Field label={t('deep.separator')}>
              <select
                class="input"
                value={settings.separator ?? 'demucs'}
                disabled={working}
                onchange={(e) =>
                  edit({ separator: e.currentTarget.value === 'small' ? 'small' : 'demucs' })}
              >
                <option value="demucs">Demucs</option>
                <option value="small" disabled={!status.small_installed}>Stem Fission Small</option>
              </select>
            </Field>
            {#if !status.small_installed}
              <button class="btn" aria-disabled={working} onclick={() => act('install_small')}>
                {t('deep.install_small')}
              </button>
            {/if}
          </div>
          <p class="hint max-w-prose">{t('deep.small_help')}</p>
          <label class="flex min-h-10 items-center gap-3">
            <input
              type="checkbox"
              class="switch"
              checked={settings.stems ?? false}
              disabled={sending}
              onchange={(e) => edit({ stems: e.currentTarget.checked })}
            />
            {t('deep.stems')}
          </label>
          <p class="hint max-w-prose">{t('deep.stems_help')}</p>
          <div>
            <button
              class="btn btn-quiet"
              aria-disabled={working}
              onclick={() => act('clear_stems')}
            >
              {t('deep.clear_stems')}
            </button>
          </div>
        </div>
        <div class="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
          <Field label={t('deep.threads')}>
            <select
              class="input"
              value={settings.threads}
              disabled={sending}
              onchange={(e) => edit({ threads: Number(e.currentTarget.value) })}
            >
              {#each Array(Math.min(16, status.cpus)) as _, i (i)}<option value={i + 1}>
                  {i + 1}
                </option>{/each}
            </select>
          </Field>
          <Field label={t('deep.parallel')}>
            <select
              class="input"
              value={gpu || small ? 1 : Math.min(settings.threads, settings.parallel ?? 0)}
              disabled={sending || gpu || small}
              onchange={(e) => edit({ parallel: Number(e.currentTarget.value) })}
            >
              <option value={0}>{t('deep.auto_jobs')}</option>
              {#each [1, 2, 3, 4] as n (n)}
                <option value={n} disabled={n > settings.threads}>{n}</option>
              {/each}
            </select>
          </Field>
          {#each schedule as key (key)}
            <Field label={t(`deep.${key}`)}>
              <select
                class="input num"
                value={settings[key]}
                disabled={sending}
                onchange={(e) => edit({ [key]: Number(e.currentTarget.value) })}
              >
                {#each hours as hour (hour)}<option value={hour}>
                    {String(hour).padStart(2, '0')}:00
                  </option>{/each}
              </select>
            </Field>
          {/each}
        </div>
        <p class="hint">{t('deep.hours')}</p>
        {#if status.external}
          <label class="flex min-h-10 items-center gap-3">
            <input
              type="checkbox"
              class="switch"
              checked={gpu}
              disabled={sending}
              onchange={(e) => edit({ gpu: e.currentTarget.checked })}
            />
            {t('deep.gpu')}
          </label>
        {/if}
        <p class="hint">
          {t('deep.capacity', { n: status.slots })}
          {status.external ? t('deep.cuda') : t('deep.cpu_only')}
        </p>
        <details
          class="rounded-lg border border-line p-3"
          ontoggle={(e) => loadFolders(e.currentTarget.open)}
        >
          <summary class="cursor-pointer font-medium">{t('deep.exclusions')}</summary>
          <div class="mt-3 grid gap-3">
            <p class="hint max-w-prose">{t('deep.rules')} {t('deep.patterns')}</p>
            {#if folders.length}
              <select
                class="input"
                aria-label={t('deep.pick_folder')}
                disabled={sending}
                onchange={(e) => addFolder(e.currentTarget)}
              >
                <option value="">{t('deep.pick_folder')}</option>
                {#each folders as folder (folder)}<option value={folder}>{folder}</option>{/each}
              </select>
            {/if}
            <div class="grid gap-3 sm:grid-cols-2">
              {#each ruleFields as key (key)}
                <Field label={t(`deep.${key}`)}>
                  <textarea
                    class="input"
                    rows="3"
                    spellcheck="false"
                    maxlength="8192"
                    placeholder={examples[key]}
                    value={exclusions[key]}
                    disabled={sending}
                    oninput={(e) =>
                      edit({ exclusions: { ...exclusions, [key]: e.currentTarget.value } })}
                  ></textarea>
                </Field>
              {/each}
              {#each limits as key (key)}
                <Field label={t(`deep.${key}`)}>
                  <input
                    class="input num"
                    type="number"
                    min="30"
                    max="600"
                    step="1"
                    value={exclusions[key]}
                    disabled={sending}
                    aria-invalid={!valid}
                    oninput={(e) =>
                      edit({ exclusions: { ...exclusions, [key]: e.currentTarget.valueAsNumber } })}
                  />
                </Field>
              {/each}
            </div>
            {#if !valid}<p class="text-sm text-bad" role="alert">{t('deep.duration_error')}</p>{/if}
            <p class="hint max-w-prose">{t('deep.apply_rules')}</p>
            {#if !dirty}<a
                class="hint justify-self-start underline"
                href="/library?view=deep_excluded"
              >
                {t('deep.review')}
              </a>{/if}
          </div>
        </details>
        <button
          class="btn btn-primary justify-self-start"
          aria-disabled={!dirty || busy || !valid}
          onclick={() => dirty && valid && change(edits, true)}
        >
          {t('deep.save')}
        </button>
      </div>
    {/if}
    {#if present || status.queued || status.running != null}
      <div class="grid gap-2 border-t border-line pt-3">
        <h3>{t('deep.queue')}</h3>
        <p class="num flex flex-wrap gap-x-3 gap-y-1 text-sm" role="status">
          <span>{t('deep.pending', { n: status.queued })}</span>
          {#if status.paused}<span class="font-medium">
              {has(pause) ? t(pause) : t('state.paused')}
            </span>{/if}
        </p>
        <DeepCurrent queue={status} />
        <div class="flex flex-wrap gap-2">
          <button
            class="btn"
            aria-disabled={busy}
            onclick={() => change({ paused: !settings.paused })}
          >
            {t(settings.paused ? 'deep.resume' : 'deep.pause')}
          </button>
          <button
            class="btn btn-bad"
            aria-disabled={busy || !status.queued}
            onclick={() => status.queued && act('clear')}
          >
            {t('deep.clear')}
          </button>
          <a class="btn" href="/library">{t('nav.library')}</a>
        </div>
      </div>
    {/if}
  {/if}
</section>

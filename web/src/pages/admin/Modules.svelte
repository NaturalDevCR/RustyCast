<script lang="ts">
  import { Upload } from '@lucide/svelte'
  import { tick, untrack } from 'svelte'
  import { api, ok, send, type S } from '../../lib/api'
  import { bytes, dateTime } from '../../lib/format'
  import { has, t } from '../../lib/i18n.svelte'
  import { live, newVersion } from '../../lib/live.svelte'
  import { attempt, toasts } from '../../lib/toast.svelte'
  import { ask } from '../../ui/ask.svelte'
  import Field from '../../ui/Field.svelte'
  import DeepAnalysis from './DeepAnalysis.svelte'

  const PATH = '/api/v1/modules/downloader'
  const NAMES: Record<S['Tool'], string> = {
    yt_dlp: 'yt-dlp',
    ffmpeg: 'FFmpeg',
    quickjs: 'QuickJS',
  }
  const SITES: Record<S['Site'], string> = { youtube: 'YouTube', soundcloud: 'SoundCloud' }
  /** The server takes no larger cookie file. */
  const MAX_COOKIES = 1 << 20

  let text = $state('')
  /** A request is on its way. */
  let sending = $state(false)
  const m = $derived(live.module)
  const busy = $derived(sending || !!m?.busy)
  /** What the last test of YouTube says about the versions in use, if it is not good. */
  const youtube = $derived(
    m?.untested ? t('module.untested') : m?.youtube ? t('module.youtube') : null,
  )
  const problem = $derived.by(() => {
    if (!m?.problem) return null
    const key = `module.problem.${m.problem.code}`
    return t(has(key) ? key : 'module.problem.unknown')
  })

  // Buttons come and go. Focus stays near where it was, and does not jump back to the start.
  let root: HTMLElement
  let focused: Element | null = null
  let part: Element | null = null
  function remember(e: FocusEvent) {
    focused = e.target as Element
    part = focused.closest('li, section')
  }
  $effect(() => {
    void m
    tick().then(() => {
      if (!focused || focused.isConnected || document.activeElement !== document.body) return
      const from = part?.isConnected ? part : root
      // In the row of a tool its last button, which is always there, and elsewhere the heading.
      const next = from?.matches('li') ? [...from.querySelectorAll('button')].at(-1) : undefined
      ;(next ?? from?.querySelector('h2'))?.focus()
    })
  })
  async function confirmed(question: string, action: string) {
    const opener = document.activeElement as HTMLElement | null
    const yes = await ask(question, action)
    // The dialog does not give focus back by itself.
    await tick()
    opener?.focus()
    return yes
  }

  // How jobs end is told where one is working: the card at the top can be far away.
  /** A job that was started here and has something to say when it ends well. */
  type Started =
    { job: 'test' | 'check' | 'youtube' } | { job: 'update'; tool: S['Tool']; from: string }
  let started: Started | null = null
  let running = false
  let last: S['ModuleStatus'] | null = null
  $effect(() => {
    const now = m
    untrack(() => {
      const before = last
      last = now
      if (!now) return
      const { code, message } = now.problem ?? {}
      // Not what was there when the page was opened.
      if (before && code && (code !== before.problem?.code || message !== before.problem.message))
        toasts.show(problem!, true)
      if (now.busy) running = true
      else if (running && started) {
        if (!now.problem) tell(started, now)
        started = null
      }
    })
  })
  // The end of a job can be lost with the connection. A later one is not to be taken for it.
  $effect(() => {
    void live.connections
    started = null
  })
  function tell(done: Started, now: S['ModuleStatus']) {
    if (done.job === 'test') {
      const answer = now.cookies.youtube
      if (answer !== 'untested') toasts.show(t(`cookies.${answer}`), answer === 'rejected')
      return
    }
    if (done.job === 'youtube') {
      toasts.show(youtube ?? t('module.youtube_works'), !!youtube)
      return
    }
    let found = now.tools.some(newVersion)
    if (done.job === 'update') {
      const { tool, from } = done
      found = now.tools.some((x) => x.tool === tool && (x.active.name !== from || newVersion(x)))
    }
    if (!found) toasts.show(t('module.no_news'))
  }

  /** Every answer contains the new state. Buttons stay focusable while busy, so this checks. */
  async function act(method: string, path: string, done?: string, body?: BodyInit) {
    if (!m || busy) return false
    sending = true
    const worked = await attempt(
      () => live.takeModule(() => send<S['ModuleStatus']>(method, PATH + path, body)),
      done,
    )
    sending = false
    return worked
  }
  async function job(what: Started, path: string) {
    if (busy) return
    // Before asking: events can arrive before the answer.
    started = what
    running = false
    if (!(await act('POST', path))) started = null
  }
  /** Asks first, and says why nothing happens if a job has started in the meantime. */
  async function sure(question: string, action: string) {
    if (!(await confirmed(question, action))) return false
    if (m?.busy) toasts.show(t('error.module_busy'), true)
    return !m?.busy
  }

  async function install() {
    if (!m || busy) return
    const n = m.system_ffmpeg ? 40 : 100
    if (m.state === 'broken' || (await sure(t('module.install_ask', { n }), t('module.install'))))
      await act('POST', '')
  }
  async function remove() {
    if (busy) return
    if (await sure(t('module.remove_ask'), t('module.remove'))) await act('DELETE', '')
  }

  // Typed cookies go with the module, whoever removes it.
  $effect(() => {
    if (m?.state === 'not_installed') text = ''
  })
  function tooLarge(size: number) {
    if (size <= MAX_COOKIES) return false
    text = ''
    toasts.show(t('error.cookies_too_large'), true)
    return true
  }
  async function pick(input: HTMLInputElement) {
    const chosen = input.files?.[0]
    // Or choosing the same file again, once corrected, would do nothing.
    input.value = ''
    // Not even read if the server would not take it.
    if (!chosen || tooLarge(chosen.size)) return
    await attempt(async () => (text = await chosen.text()))
  }
  async function saveCookies() {
    if (!text || tooLarge(new Blob([text]).size)) return
    if (await act('PUT', '/cookies', t('saved'), text)) text = ''
  }

  async function change(body: Partial<S['ModuleSettings']>) {
    sending = true
    const full = { channel: null, settings: null, ...body }
    const changed = await attempt(
      () => live.takeModule(() => ok(api.PATCH(PATH, { body: full }))),
      t('saved'),
    )
    sending = false
    return changed
  }
  async function channel(select: HTMLSelectElement) {
    // It stays enabled, to keep the focus.
    if (!busy && (await change({ channel: select.value as S['Channel'] }))) return
    if (m) select.value = m.channel
  }

  /** What has been typed, until it is saved. */
  let edited = $state<S['DownloadSettings'] | null>(null)
  const settings = $derived(edited ?? m?.settings)
  const edit = (part: Partial<S['DownloadSettings']>) => (edited = { ...settings!, ...part })
  async function saveSettings() {
    if (edited && !busy && (await change({ settings: $state.snapshot(edited) }))) edited = null
  }
</script>

<DeepAnalysis />
<div class="grid gap-5" bind:this={root} onfocusin={remember}>
  {#if m}
    <section class="panel grid gap-3 p-4">
      <div class="flex flex-wrap items-start justify-between gap-3">
        <div class="grid gap-1">
          <h2 tabindex="-1">{t('module.downloader')}</h2>
          <p class="hint max-w-prose">{t('module.help')}</p>
          <!-- Says what is being done, not how far it is: that changes twice a second. -->
          <p role="status" class="font-medium">
            {#if m.busy}
              {t('module.working')}
              {#if m.work?.tool}{NAMES[m.work.tool]}{/if}
            {/if}
          </p>
        </div>
        {#if m.state === 'not_installed' || m.state === 'broken'}
          <button class="btn btn-primary" onclick={install} aria-disabled={busy}>
            {t(m.state === 'broken' ? 'module.repair' : 'module.install')}
          </button>
        {/if}
      </div>
      {#if m.busy && m.work?.total}
        <div class="grid gap-1">
          <span class="block h-2 overflow-hidden rounded-full bg-line" aria-hidden="true">
            <span class="block h-full bg-accent" style:width="{(m.work.done / m.work.total) * 100}%"
            ></span>
          </span>
          <span class="num hint">{bytes(m.work.done)} / {bytes(m.work.total)}</span>
        </div>
      {/if}
      {#if m.state === 'broken'}
        <p class="font-medium text-bad" role="alert">{t('module.broken')}</p>
      {/if}
      {#if m.problem}
        <p class="font-medium text-bad">{problem}</p>
        <details>
          <summary class="hint">{t('module.details')}</summary>
          <p class="hint break-words" lang="en">{m.problem.message}</p>
        </details>
      {/if}
      {#if m.state === 'broken' && m.system_ffmpeg}
        <p class="hint">{t('module.system_ffmpeg')}</p>
      {/if}
    </section>

    {#if m.state === 'ready'}
      <section class="panel">
        <h2 class="sr-only" tabindex="-1">{t('module.tools')}</h2>
        <ul>
          {#each m.tools as x (x.tool)}
            {const name = $derived(NAMES[x.tool])}
            <li class="flex flex-wrap items-center gap-x-3 gap-y-2 border-b border-line px-4 py-3">
              <div class="min-w-0 grow">
                <p class="flex flex-wrap items-center gap-x-3 gap-y-1">
                  <span class="min-w-20 font-medium">{name}</span>
                  <span class="num break-all">{x.active.name}</span>
                  {#if newVersion(x)}
                    <span class="tag bg-accent-soft text-ink">
                      {t('module.new', { version: newVersion(x)!.name })}
                    </span>
                  {/if}
                </p>
                {#if x.waiting}
                  {const text = $derived(x.untested ? 'module.waiting_untested' : 'module.waiting')}
                  <p class="hint">{t(text, { version: x.waiting.name })}</p>
                {/if}
              </div>
              <div class="flex flex-wrap gap-2">
                {#if x.waiting}
                  {const label = $derived(t('module.activate', { version: x.waiting.name }))}
                  <button
                    class="btn whitespace-normal"
                    aria-disabled={busy}
                    aria-label="{label}: {name}"
                    onclick={(e) => e.detail < 2 && act('POST', `/tools/${x.tool}/activate`)}
                  >
                    {label}
                  </button>
                {/if}
                {#if x.previous}
                  {const label = $derived(t('module.rollback', { version: x.previous.name }))}
                  <button
                    class="btn whitespace-normal"
                    aria-disabled={busy}
                    aria-label="{label}: {name}"
                    onclick={(e) => e.detail < 2 && act('POST', `/tools/${x.tool}/rollback`)}
                  >
                    {label}
                  </button>
                {/if}
                <button
                  class="btn"
                  aria-disabled={busy}
                  aria-label="{t('module.update')}: {name}"
                  onclick={() =>
                    job(
                      { job: 'update', tool: x.tool, from: x.active.name },
                      `/tools/${x.tool}/update`,
                    )}
                >
                  {t('module.update')}
                </button>
              </div>
            </li>
          {/each}
        </ul>
        <div class="grid gap-4 p-4">
          {#if m.system_ffmpeg}<p class="hint">{t('module.system_ffmpeg')}</p>{/if}
          <Field
            label={t('module.channel')}
            hint={t('module.channel.help')}
            class="max-w-sm justify-self-start"
          >
            <select
              class="input aria-disabled:cursor-not-allowed aria-disabled:opacity-45"
              value={m.channel}
              aria-disabled={busy}
              onchange={(e) => channel(e.currentTarget)}
            >
              <option value="stable">{t('module.channel.stable')}</option>
              <option value="nightly">{t('module.channel.nightly')}</option>
            </select>
          </Field>
          <div class="flex flex-wrap items-center gap-3">
            <button
              class="btn"
              aria-disabled={busy}
              onclick={() => job({ job: 'check' }, '/check')}
            >
              {t('module.check')}
            </button>
            {#if m.checked_at}
              <span class="hint">{t('module.checked', { time: dateTime(m.checked_at) })}</span>
            {/if}
            <button
              class="btn"
              aria-disabled={busy}
              onclick={() => job({ job: 'youtube' }, '/test')}
            >
              {t('module.test')}
            </button>
          </div>
          {#if youtube}
            <p class="rounded-lg bg-warn-soft px-3 py-2 text-sm">{youtube}</p>
            <details>
              <summary class="hint">{t('module.details')}</summary>
              <p class="hint break-words" lang="en">{m.untested ?? m.youtube}</p>
            </details>
          {/if}
        </div>
      </section>
    {/if}
    {#if m.state === 'ready' && settings}
      <section class="panel grid gap-4 p-4">
        <h2 tabindex="-1">{t('nav.downloads')}</h2>
        <div class="grid gap-4 sm:grid-cols-2">
          <Field label={t('module.parallel')} hint={t('module.parallel.help')}>
            <select
              class="input"
              value={settings.parallel}
              onchange={(e) => edit({ parallel: Number(e.currentTarget.value) })}
            >
              {#each [1, 2, 3, 4] as n (n)}<option value={n}>{n}</option>{/each}
            </select>
          </Field>
          <Field label={t('module.wait')} hint={t('module.wait.help')}>
            <input
              class="input"
              type="number"
              min="0"
              max="300"
              value={settings.wait}
              oninput={(e) => edit({ wait: Math.round(e.currentTarget.valueAsNumber || 0) })}
            />
          </Field>
          <Field label={t('module.hourly')} hint={t('module.hourly.help')}>
            <input
              class="input"
              type="number"
              min="0"
              max="2000"
              value={settings.hourly}
              oninput={(e) => edit({ hourly: Math.round(e.currentTarget.valueAsNumber || 0) })}
            />
          </Field>
        </div>
        <label class="flex min-h-10 items-center gap-3">
          <input
            type="checkbox"
            class="switch"
            checked={settings.other_sites}
            onchange={(e) => edit({ other_sites: e.currentTarget.checked })}
          />
          <span>
            {t('module.other_sites')}
            <span class="hint block max-w-prose">{t('module.other_sites.help')}</span>
          </span>
        </label>
        <button
          class="btn btn-primary justify-self-start"
          aria-disabled={!edited || busy}
          onclick={saveSettings}
        >
          {t('save')}
        </button>
      </section>
    {/if}
    <!-- They can be deleted even if the tools do not work. -->
    {#if m.state === 'ready' || (m.state === 'broken' && m.cookies.sites.length)}
      <section class="panel grid gap-3 p-4">
        <h2 tabindex="-1">Cookies</h2>
        {#if m.state === 'ready'}
          <p class="hint max-w-prose">{t('cookies.help')}</p>
          <p class="max-w-prose rounded-lg bg-warn-soft px-3 py-2 text-sm" role="note">
            {t('cookies.risk')}
          </p>
        {/if}
        {#each m.cookies.sites as s (s.site)}
          <p>
            <span class="font-medium">{SITES[s.site]}:</span>
            {t(s.logged_in ? 'cookies.session' : 'cookies.no_session')}{s.logged_in && s.expires_at
              ? ` ${t('cookies.until', { time: dateTime(s.expires_at) })}`
              : ''}.
            {#if s.site === 'youtube'}{t(`cookies.${m.cookies.youtube}`)}{/if}
          </p>
        {/each}
        {#if m.cookies.uploaded_at}
          <p class="hint">{t('cookies.saved', { time: dateTime(m.cookies.uploaded_at) })}</p>
        {/if}
        {#if m.state === 'ready'}
          <!-- Like the other uploads: the field of the browser speaks its own language. -->
          <label class="btn justify-self-start focus-within:outline-2 focus-within:outline-accent">
            <Upload size={18} aria-hidden="true" />{t('cookies.file')}
            <input
              type="file"
              accept=".txt,text/plain"
              class="sr-only"
              onchange={(e) => pick(e.currentTarget)}
            />
          </label>
          <Field label={t('cookies.content')}>
            <textarea
              class="input font-mono"
              rows="4"
              bind:value={text}
              autocomplete="off"
              spellcheck="false"></textarea>
          </Field>
        {/if}
        <div class="flex flex-wrap gap-2">
          {#if m.state === 'ready'}
            <button class="btn btn-primary" aria-disabled={!text || busy} onclick={saveCookies}>
              {t('cookies.save')}
            </button>
            <!-- The test asks YouTube, so it needs cookies of YouTube. -->
            {#if m.cookies.sites.some((s) => s.site === 'youtube')}
              <button
                class="btn"
                aria-disabled={busy}
                onclick={() => job({ job: 'test' }, '/cookies/test')}
              >
                {t('cookies.test')}
              </button>
            {/if}
          {/if}
          {#if m.cookies.sites.length}
            <button class="btn" aria-disabled={busy} onclick={() => act('DELETE', '/cookies')}>
              {t('cookies.delete')}
            </button>
          {/if}
        </div>
      </section>
    {/if}
    {#if m.state === 'ready' || m.state === 'broken'}
      <button class="btn btn-bad justify-self-start" onclick={remove} aria-disabled={busy}>
        {t('module.remove')}
      </button>
    {/if}
  {/if}
</div>

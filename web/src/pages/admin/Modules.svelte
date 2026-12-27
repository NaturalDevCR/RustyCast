<script lang="ts">
  import { Upload } from '@lucide/svelte'
  import { tick } from 'svelte'
  import { api, ok, send, type S } from '../../lib/api'
  import { bytes, dateTime } from '../../lib/format'
  import { has, t } from '../../lib/i18n.svelte'
  import { live } from '../../lib/live.svelte'
  import { attempt, toasts } from '../../lib/toast.svelte'
  import { ask } from '../../ui/ask.svelte'
  import Field from '../../ui/Field.svelte'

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
  let file = $state<HTMLInputElement>()
  const m = $derived(live.module)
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

  /** Every answer contains the new state. Buttons stay focusable while busy, so this checks. */
  async function act(method: string, path: string, done?: string, body?: BodyInit) {
    if (!m || m.busy) return false
    return attempt(
      () => live.takeModule(() => send<S['ModuleStatus']>(method, PATH + path, body)),
      done,
    )
  }

  async function install() {
    if (!m || m.busy) return
    const n = m.system_ffmpeg ? 40 : 100
    if (
      m.state === 'broken' ||
      (await confirmed(t('module.install_ask', { n }), t('module.install')))
    )
      await act('POST', '')
  }
  async function remove() {
    if (!m || m.busy) return
    if (!(await confirmed(t('module.remove_ask'), t('module.remove')))) return
    if (await act('DELETE', '')) forget()
  }

  function forget() {
    text = ''
    if (file) file.value = ''
  }
  function tooLarge(size: number) {
    if (size <= MAX_COOKIES) return false
    forget()
    toasts.show(t('error.cookies_too_large'), true)
    return true
  }
  async function pick(input: HTMLInputElement) {
    const chosen = input.files?.[0]
    // Not even read if the server would not take it.
    if (!chosen || tooLarge(chosen.size)) return
    await attempt(async () => (text = await chosen.text()))
  }
  async function saveCookies() {
    if (!text || tooLarge(new Blob([text]).size)) return
    if (await act('PUT', '/cookies', t('saved'), text)) forget()
  }

  async function channel(select: HTMLSelectElement) {
    const body = { channel: select.value as S['Channel'] }
    const changed = await attempt(
      () => live.takeModule(() => ok(api.PATCH(PATH, { body }))),
      t('saved'),
    )
    if (!changed && m) select.value = m.channel
  }
</script>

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
          <button class="btn btn-primary" onclick={install} aria-disabled={m.busy}>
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
        <p class="font-medium text-bad" role="alert">{problem}</p>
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
                  {#if x.update && x.update.name !== x.waiting?.name}
                    <span class="tag bg-accent-soft text-ink">
                      {t('module.new', { version: x.update.name })}
                    </span>
                  {/if}
                </p>
                {#if x.waiting}
                  <p class="hint">{t('module.waiting', { version: x.waiting.name })}</p>
                {/if}
              </div>
              <div class="flex flex-wrap gap-2">
                {#if x.waiting}
                  {const label = $derived(t('module.activate', { version: x.waiting.name }))}
                  <button
                    class="btn whitespace-normal"
                    aria-disabled={m.busy}
                    aria-label="{label}: {name}"
                    onclick={() => act('POST', `/tools/${x.tool}/activate`)}
                  >
                    {label}
                  </button>
                {/if}
                {#if x.previous}
                  {const label = $derived(t('module.rollback', { version: x.previous.name }))}
                  <button
                    class="btn whitespace-normal"
                    aria-disabled={m.busy}
                    aria-label="{label}: {name}"
                    onclick={() => act('POST', `/tools/${x.tool}/rollback`)}
                  >
                    {label}
                  </button>
                {/if}
                <button
                  class="btn"
                  aria-disabled={m.busy}
                  aria-label="{t('module.update')}: {name}"
                  onclick={() => act('POST', `/tools/${x.tool}/update`)}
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
              class="input"
              value={m.channel}
              disabled={m.busy}
              onchange={(e) => channel(e.currentTarget)}
            >
              <option value="stable">{t('module.channel.stable')}</option>
              <option value="nightly">{t('module.channel.nightly')}</option>
            </select>
          </Field>
          <div class="flex flex-wrap items-center gap-3">
            <button class="btn" aria-disabled={m.busy} onclick={() => act('POST', '/check')}>
              {t('module.check')}
            </button>
            {#if m.checked_at}
              <span class="hint">{t('module.checked', { time: dateTime(m.checked_at) })}</span>
            {/if}
          </div>
          {#if m.youtube}
            <p class="rounded-lg bg-warn-soft px-3 py-2 text-sm">{t('module.youtube')}</p>
            <details>
              <summary class="hint">{t('module.details')}</summary>
              <p class="hint break-words" lang="en">{m.youtube}</p>
            </details>
          {/if}
        </div>
      </section>

      <section class="panel grid gap-3 p-4">
        <h2 tabindex="-1">Cookies</h2>
        <p class="hint max-w-prose">{t('cookies.help')}</p>
        <p class="max-w-prose rounded-lg bg-warn-soft px-3 py-2 text-sm" role="note">
          {t('cookies.risk')}
        </p>
        {#each m.cookies.sites as s (s.site)}
          <p>
            <span class="font-medium">{SITES[s.site]}:</span>
            {t(s.logged_in ? 'cookies.session' : 'cookies.no_session')}{s.logged_in && s.expires_at
              ? ` ${t('cookies.until', { time: dateTime(s.expires_at) })}`
              : ''}.
            {#if s.site === 'youtube'}{t(`cookies.${m.cookies.youtube}`)}{/if}
          </p>
        {/each}
        <!-- Like the other uploads: the field of the browser speaks its own language. -->
        <label class="btn justify-self-start focus-within:outline-2 focus-within:outline-accent">
          <Upload size={18} aria-hidden="true" />{t('cookies.file')}
          <input
            type="file"
            accept=".txt,text/plain"
            class="sr-only"
            bind:this={file}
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
        <div class="flex flex-wrap gap-2">
          <button class="btn btn-primary" aria-disabled={!text || m.busy} onclick={saveCookies}>
            {t('cookies.save')}
          </button>
          <!-- The test asks YouTube, so it needs cookies of YouTube. -->
          {#if m.cookies.sites.some((s) => s.site === 'youtube')}
            <button class="btn" aria-disabled={m.busy} onclick={() => act('POST', '/cookies/test')}>
              {t('cookies.test')}
            </button>
          {/if}
          {#if m.cookies.uploaded_at}
            <button class="btn" aria-disabled={m.busy} onclick={() => act('DELETE', '/cookies')}>
              {t('cookies.delete')}
            </button>
          {/if}
        </div>
      </section>
    {/if}
    {#if m.state === 'ready' || m.state === 'broken'}
      <button class="btn btn-bad justify-self-start" onclick={remove} aria-disabled={m.busy}>
        {t('module.remove')}
      </button>
    {/if}
  {/if}
</div>

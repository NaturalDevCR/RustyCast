<script lang="ts">
  import { ArrowDownToLine, KeyRound } from '@lucide/svelte'
  import { api, ok, type S } from '../../lib/api'
  import { bytes, dateTime } from '../../lib/format'
  import { serverText, t } from '../../lib/i18n.svelte'
  import { attempt } from '../../lib/toast.svelte'
  import { ask } from '../../ui/ask.svelte'
  import Copy from '../../ui/Copy.svelte'
  import Field from '../../ui/Field.svelte'

  let status = $state.raw<S['MigrationStatus']>()
  let method = $state<S['LoginMethod']>('code')
  let address = $state('')
  let name = $state('')
  let credential = $state('')
  let busy = $state(false)
  let minutes = $state(15)
  const intervals = [5, 15, 30, 60]
  const phase = $derived(status?.phase)
  const active = $derived(
    phase === 'database' ||
      phase === 'preparing' ||
      phase === 'copying' ||
      phase === 'syncing' ||
      phase === 'verifying' ||
      phase === 'activating',
  )
  const request = (body: S['MigrationRequest']) => ok(api.POST('/api/v1/migration', { body }))

  async function run(body: S['MigrationRequest']) {
    busy = true
    credential = ''
    await attempt(async () => {
      status = await request(body)
      if (status.phase === 'preview' && status.sync_peer) minutes = status.minutes || 15
    })
    busy = false
  }
  run({ action: 'status' })

  $effect(() => {
    if (busy || phase === 'preview' || (!active && phase !== 'offering' && !status?.sync_peer))
      return
    const delay = active || phase === 'offering' ? 4000 : 15000
    let stopped = false
    let timer: ReturnType<typeof setTimeout>
    async function refresh() {
      try {
        const result = await request({ action: 'status' })
        if (!stopped && result.phase !== 'offering') status = result
      } catch {
        // The panel restarts at cutover. Keep polling until it comes back.
      }
      if (!stopped) timer = setTimeout(refresh, delay)
    }
    timer = setTimeout(refresh, delay)
    return () => {
      stopped = true
      clearTimeout(timer)
    }
  })

  function probe(event: SubmitEvent) {
    event.preventDefault()
    run({
      action: 'probe',
      method,
      address: address.trim(),
      name: name.trim(),
      credential: method === 'password' ? credential : credential.trim(),
    })
  }

  async function prepare() {
    if (!status?.code || !status.address) return
    await run({ action: 'prepare', code: status.code, address: status.address, minutes })
  }

  async function unpair() {
    if (await ask(t('move.unpair_ask'), t('move.unpair'))) await run({ action: 'unpair' })
  }

  async function discard() {
    if (await ask(t('move.discard_ask'), t('move.discard'))) {
      await run({ action: 'discard' })
    }
  }

  async function activatePrepared() {
    const address = status?.sync_peer
    if (!address || status?.sync_source !== false) return
    if (await ask(t('move.confirm', { address }), t('move.replace'))) {
      await run({ action: 'activate_prepared', address, replace: true })
    }
  }

  async function replace() {
    if (!status?.code || !status.address) return
    const { code, address } = status
    if (await ask(t('move.confirm', { address }), t('move.replace'))) {
      await run({ action: 'pull', code, address, replace: true })
    }
  }
</script>

{#if phase === 'unavailable'}
  <p class="hint max-w-prose">{t('move.unavailable')}</p>
{:else if status}
  <p class="hint max-w-prose">{t('move.help')}</p>
  {#if active}
    <section class="panel grid gap-3 p-5" aria-live="polite">
      <h2>
        {t(
          phase === 'database'
            ? 'move.database'
            : phase === 'copying' || phase === 'preparing'
              ? 'move.copying'
              : phase === 'syncing'
                ? 'move.syncing'
                : phase === 'verifying'
                  ? 'move.verifying'
                  : 'move.activating',
        )}
      </h2>
      {#if status.bytes != null && status.total}
        <progress class="w-full accent-accent" value={status.bytes} max={status.total}></progress>
        <p class="hint">{bytes(status.bytes)} / ≈ {bytes(status.total)}</p>
      {/if}
      <p>
        {t(
          phase === 'preparing' || phase === 'database'
            ? 'move.live'
            : phase === 'copying'
              ? 'move.auto'
              : 'move.reconnect',
        )}
      </p>
    </section>
  {:else if phase === 'offering'}
    <section class="panel grid gap-3 p-5">
      <h2>{t('move.offer')}</h2>
      <p>{t('move.expires')}</p>
      {#if status.code}<Copy value={status.code} label={t('move.code')} />{/if}
    </section>
  {:else if phase === 'preview' && status.address && status.total}
    <section class="panel grid gap-3 p-5">
      <h2>{status.address} · ≈ {bytes(status.total)}</h2>
      <p class="max-w-prose">{t('move.preview')}</p>
      {#if status.bytes}<p class="hint">{t('move.reusable', { size: bytes(status.bytes) })}</p>{/if}
      <Field label={t('move.frequency')} hint={t('move.interval_hint')} class="max-w-md">
        <select class="input" bind:value={minutes} disabled={busy}>
          {#if !status.sync_peer}<option value={0}>{t('move.once')}</option>{/if}
          {#each intervals as n}
            <option value={n}>{t('move.every', { n })}</option>
          {/each}
        </select>
      </Field>
      <div class="flex flex-wrap gap-2">
        <button class="btn btn-primary" disabled={busy} onclick={prepare}>
          {t('move.prepare')}
        </button>
        <button class="btn" disabled={busy} onclick={replace}>
          {t('move.replace')}
        </button>
        <button class="btn" disabled={busy} onclick={() => run({ action: 'status' })}>
          {t('cancel')}
        </button>
      </div>
    </section>
  {:else}
    {#if status.sync_error}
      <p role="alert">{t('move.sync_error')} {serverText(status.sync_error)}</p>
    {/if}
    {#if status.sync_peer}
      <section class="panel grid gap-3 p-5">
        <h2>{t('move.recurring')} · {status.sync_peer}</h2>
        {#if status.sync_source}
          <p class="max-w-prose">{t('move.permission')}</p>
        {:else}
          <div class="grid items-end gap-4 sm:grid-cols-3">
            <Field label={t('move.frequency')}>
              <select
                class="input"
                value={status.minutes ?? 0}
                disabled={busy}
                onchange={(e) =>
                  run({ action: 'schedule', minutes: Number(e.currentTarget.value) })}
              >
                <option value={0}>{t('move.paused')}</option>
                {#each intervals as n}
                  <option value={n}>{t('move.every', { n })}</option>
                {/each}
              </select>
            </Field>
            <div>
              <p class="hint">{t('move.last')}</p>
              <p>{dateTime(status.last_sync)}</p>
            </div>
            <div>
              <p class="hint">{t('move.upcoming')}</p>
              <p>{status.minutes ? dateTime(status.next_sync) : t('move.paused')}</p>
            </div>
          </div>
          <p class="hint max-w-prose">{t('move.waiting')}</p>
        {/if}
        <div class="flex flex-wrap gap-2">
          {#if !status.sync_source}
            <button class="btn" disabled={busy} onclick={() => run({ action: 'refresh' })}>
              {t('move.refresh')}
            </button>
          {/if}
          <button class="btn" disabled={busy} onclick={unpair}>{t('move.unpair')}</button>
        </div>
      </section>
    {/if}
    {#if phase === 'prepared'}
      <section class="panel grid gap-3 p-5">
        <h2>{t('move.ready')}{status.bytes ? ' · ' + bytes(status.bytes) : ''}</h2>
        {#if status.database_at && status.database_bytes}
          <p class="hint">
            {t('move.snapshot', {
              size: bytes(status.database_bytes),
              when: dateTime(status.database_at),
            })}
          </p>
        {:else}
          <p class="hint">{t('move.no_snapshot')}</p>
        {/if}
        {#if !status.sync_peer}<p class="max-w-prose">{t('move.next')}</p>{/if}
        <div class="flex flex-wrap gap-2">
          {#if status.sync_peer && status.sync_source === false && status.database_at && status.database_bytes}
            <button class="btn btn-primary" disabled={busy} onclick={activatePrepared}>
              {t('move.replace')}
            </button>
          {/if}
          <button class="btn" disabled={busy} onclick={discard}>{t('move.discard')}</button>
        </div>
      </section>
    {:else if phase === 'failed'}
      <p role="alert">{t('move.failed')} {serverText(status.error ?? '')}</p>
      <button class="btn justify-self-start" disabled={busy} onclick={discard}>
        {t('move.discard')}
      </button>
    {:else if phase === 'complete'}
      <p role="status">{t('move.complete', { id: status.rollback ?? '' })}</p>
    {:else if phase === 'exported'}
      <p role="alert">{t('move.exported')}</p>
    {/if}
    <div class="grid items-start gap-4 lg:grid-cols-2">
      {#if !status.sync_source}
        <form class="panel grid gap-4 p-5" onsubmit={probe}>
          <h2>{t('move.receive')}</h2>
          <Field label={t('move.method')}>
            <select
              class="input"
              bind:value={method}
              onchange={() => {
                credential = ''
                address = ''
              }}
              disabled={busy}
            >
              <option value="code">{t('move.code')}</option>
              <option value="key">{t('move.key')}</option>
              <option value="password">{t('move.password')}</option>
            </select>
          </Field>
          <Field label={t(method === 'code' ? 'move.ip' : 'move.https')}>
            <input
              class="input"
              bind:value={address}
              required
              placeholder={method === 'code' ? '192.168.1.20' : 'https://radio.example.com'}
              disabled={busy}
            />
          </Field>
          {#if method === 'password'}
            <Field label={t('user.name')}>
              <input class="input" bind:value={name} required disabled={busy} />
            </Field>
          {/if}
          <Field
            label={t(
              method === 'code' ? 'move.code' : method === 'key' ? 'move.key' : 'user.password',
            )}
          >
            <input
              class="input"
              type="password"
              autocomplete="off"
              bind:value={credential}
              required
              disabled={busy}
            />
          </Field>
          <button class="btn btn-primary justify-self-start" disabled={busy}>
            <ArrowDownToLine size={18} />{t('move.check')}
          </button>
        </form>
      {/if}
      {#if !status.sync_peer || status.sync_source}
        <section class="panel grid gap-3 p-5">
          <h2>{t('move.offer')}</h2>
          <p class="hint">{t('move.source')}</p>
          <button
            class="btn justify-self-start"
            disabled={busy}
            onclick={() => run({ action: 'offer' })}
          >
            <KeyRound size={18} />{t('move.generate')}
          </button>
        </section>
      {/if}
    </div>
  {/if}
{/if}

<script lang="ts">
  import { ArrowDownToLine, KeyRound } from '@lucide/svelte'
  import { api, ok, type S } from '../../lib/api'
  import { bytes } from '../../lib/format'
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
  const phase = $derived(status?.phase)
  const active = $derived(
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
    })
    busy = false
  }
  run({ action: 'status' })

  $effect(() => {
    if (!active && phase !== 'offering') return
    let stopped = false
    let timer: ReturnType<typeof setTimeout>
    async function refresh() {
      try {
        const result = await request({ action: 'status' })
        if (!stopped && result.phase !== 'offering') status = result
      } catch {
        // The panel restarts at cutover. Keep polling until it comes back.
      }
      if (!stopped) timer = setTimeout(refresh, 4000)
    }
    timer = setTimeout(refresh, 4000)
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
    await run({ action: 'prepare', code: status.code, address: status.address })
  }

  async function discard() {
    if (await ask(t('move.discard_ask'), t('move.discard'))) {
      await run({ action: 'discard' })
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
          phase === 'copying' || phase === 'preparing'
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
          phase === 'preparing'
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
    {#if phase === 'prepared'}
      <section class="panel grid gap-3 p-5">
        <h2>{t('move.ready')}{status.bytes ? ' · ' + bytes(status.bytes) : ''}</h2>
        <p class="max-w-prose">{t('move.next')}</p>
        <button class="btn justify-self-start" disabled={busy} onclick={discard}>
          {t('move.discard')}
        </button>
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
    </div>
  {/if}
{/if}

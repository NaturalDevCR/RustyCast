<script lang="ts">
  import { RefreshCw, Unplug } from '@lucide/svelte'
  import { api, ok, type S } from '../lib/api'
  import { country, span } from '../lib/format'
  import { full, type Full } from '../lib/full'
  import { t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Check from '../ui/Check.svelte'
  import Copy from '../ui/Copy.svelte'
  import Empty from '../ui/Empty.svelte'
  import Field from '../ui/Field.svelte'
  import Policy from '../ui/Policy.svelte'
  import SaveBar from '../ui/SaveBar.svelte'

  let { id }: { id: number } = $props()
  const params = $derived({ path: { station: id } })
  const station = $derived(live.stations.get(id)!)

  let listeners = $state.raw<S['ListenerInfo'][] | null>(null)
  let access = $state<Full<S['StationAccess']> | null>(null)
  let saved = $state('')
  let geoip = $state(true)
  let ip = $state('')
  let test = $state.raw<S['AccessResult'] | null>(null)
  const changed = $derived(access !== null && JSON.stringify(access) !== saved)

  $effect(() => {
    void station.listeners
    ok(api.GET('/api/v1/stations/{station}/listeners', { params })).then(
      (x) => (listeners = x),
      console.error,
    )
  })
  function take(x: S['StationAccess']) {
    access = full(x)
    saved = JSON.stringify(x)
  }
  $effect(() => {
    if (!live.can('admin')) return
    attempt(async () => {
      take(await ok(api.GET('/api/v1/stations/{station}/access', { params })))
      geoip = !!(await ok(api.GET('/api/v1/geoip'))).database
    })
  })

  const kick = (listener: number) =>
    attempt(async () => {
      const path = { station: id, listener }
      await ok(api.DELETE('/api/v1/stations/{station}/listeners/{listener}', { params: { path } }))
      listeners = listeners?.filter((l) => l.id !== listener) ?? null
    })

  async function save(e: SubmitEvent) {
    e.preventDefault()
    const body = $state.snapshot(access) as S['StationAccess']
    await attempt(async () => {
      take(await ok(api.PUT('/api/v1/stations/{station}/access', { params, body })))
    }, t('saved'))
  }

  function newToken() {
    const letters = 'abcdefghijkmnpqrstuvwxyz23456789'
    const random = crypto.getRandomValues(new Uint8Array(20))
    access!.token = [...random].map((n) => letters[n % letters.length]).join('')
  }

  async function check(e: SubmitEvent) {
    e.preventDefault()
    const query = { ip: ip.trim() }
    await attempt(async () => {
      const path = { station: id }
      test = await ok(
        api.GET('/api/v1/stations/{station}/access/test', { params: { path, query } }),
      )
    })
  }

  const snapcast = $derived(
    access &&
      `source = tcp://${/^[\d.]+$/.test(location.hostname) ? location.hostname : '<IP>'}:${access.pcm.port}?name=${encodeURIComponent(station.name)}&mode=client&sampleformat=48000:${access.pcm.depth === 's24' ? 24 : 16}:2&codec=flac`,
  )
</script>

<h1>{t('nav.access')}</h1>

<section class="panel">
  <h2 class="px-4 py-3">{t('listeners')} ({listeners?.length ?? 0})</h2>
  <div class="overflow-x-auto border-t border-line">
    {#if listeners?.length}
      <table class="table">
        <thead>
          <tr>
            <th>IP</th><th>{t('country')}</th><th>{t('output')}</th><th>{t('connected')}</th>
            <th>{t('player')}</th><th></th>
          </tr>
        </thead>
        <tbody>
          {#each listeners as l (l.id)}
            <tr>
              <td class="num">{l.ip}</td>
              <td class="whitespace-nowrap">{country(l.country)}</td>
              <td>{l.output}</td>
              <td class="num whitespace-nowrap">{span(live.now / 1000 - l.since)}</td>
              <td class="max-w-64 truncate text-soft" title={l.agent}>{l.agent}</td>
              <td class="w-0">
                <button
                  class="icon-btn"
                  title={t('disconnect')}
                  aria-label="{t('disconnect')}: {l.ip}"
                  onclick={() => kick(l.id)}
                >
                  <Unplug size={18} />
                </button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {:else}
      <Empty text={t('listeners.empty')} />
    {/if}
  </div>
</section>

{#if access}
  <form class="grid gap-5" onsubmit={save}>
    <section class="panel grid gap-4 p-4">
      <div>
        <h2>{t('access.who')}</h2>
        <p class="hint">{t('access.who_hint')}</p>
      </div>
      <Policy bind:policy={access.policy} />
      {#if access.policy.country_mode !== 'off' && !geoip}
        <p class="rounded-md bg-warn-soft px-4 py-2">
          {t('access.no_geoip')} <a class="underline" href="/admin/server">{t('nav.admin')}</a>
        </p>
      {/if}
    </section>
    <section class="panel grid gap-4 p-4 sm:grid-cols-2">
      <Field label={t('access.max')} hint={t('access.zero')}>
        <input class="input" type="number" min="0" required bind:value={access.max_listeners} />
      </Field>
      <Field label={t('access.max_ip')} hint={t('access.zero')}>
        <input
          class="input"
          type="number"
          min="0"
          required
          bind:value={access.max_listeners_per_ip}
        />
      </Field>
      <div class="sm:col-span-2">
        <Field label={t('access.token')} hint={t('access.token_hint')}>
          <span class="flex gap-1">
            <input class="input font-mono" bind:value={access.token} autocomplete="off" />
            <button
              type="button"
              class="icon-btn"
              title={t('access.token_new')}
              aria-label={t('access.token_new')}
              onclick={newToken}
            >
              <RefreshCw size={18} />
            </button>
          </span>
        </Field>
      </div>
    </section>
    <section class="panel grid gap-4 p-4">
      <h2>Snapcast</h2>
      <Check label={t('pcm.enable')} hint={t('pcm.hint')} bind:checked={access.pcm.enabled} />
      {#if access.pcm.enabled}
        <div class="grid gap-4 sm:grid-cols-2">
          <Field label={t('pcm.port')}>
            <input
              class="input"
              type="number"
              min="1024"
              max="65535"
              required
              bind:value={access.pcm.port}
            />
          </Field>
          <Field label={t('pcm.allow')} hint={t('pcm.allow_hint')}>
            <input
              class="input font-mono"
              required
              value={access.pcm.allow.join(', ')}
              onchange={(e) =>
                (access!.pcm.allow = e.currentTarget.value.split(/[\s,;]+/).filter(Boolean))}
            />
          </Field>
        </div>
        <Field label={t('pcm.depth')} hint={t('pcm.depth_hint')}>
          <select class="input" bind:value={access.pcm.depth}>
            <option value="s16">16 bits · 48 kHz</option>
            <option value="s24">24 bits · 48 kHz</option>
          </select>
        </Field>
        <Field label={t('pcm.line')} hint={t('pcm.line_hint')}>
          <Copy value={snapcast ?? ''} label="snapserver.conf" />
        </Field>
        <p class="hint">{t('pcm.form', { port: access.pcm.port })}</p>
        <p class="hint">{t('pcm.group')}</p>
      {/if}
    </section>
    <SaveBar {changed} ondiscard={() => (access = JSON.parse(saved))} />
  </form>

  <form class="panel grid gap-3 p-4" onsubmit={check}>
    <h2>{t('access.test')}</h2>
    <div class="flex gap-2">
      <input class="input" bind:value={ip} required placeholder="192.168.1.20" aria-label="IP" />
      <button class="btn">{t('access.check')}</button>
    </div>
    {#if test}
      <p role="status">
        <strong>{t(`verdict.${test.verdict}`)}</strong>
        {country(test.country)}
      </p>
    {/if}
  </form>
{/if}

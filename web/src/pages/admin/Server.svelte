<script lang="ts">
  import { Download, Upload } from '@lucide/svelte'
  import { api, ok, send, type S } from '../../lib/api'
  import { dateTime } from '../../lib/format'
  import { full, type Full } from '../../lib/full'
  import { t } from '../../lib/i18n.svelte'
  import { live } from '../../lib/live.svelte'
  import { attempt } from '../../lib/toast.svelte'
  import Check from '../../ui/Check.svelte'
  import Field from '../../ui/Field.svelte'
  import Policy from '../../ui/Policy.svelte'
  import SaveBar from '../../ui/SaveBar.svelte'

  let s = $state<Full<S['ServerSettings']> | null>(null)
  let saved = $state('')
  let geoip = $state.raw<S['GeoIpStatus'] | null>(null)
  let busy = $state(false)
  const changed = $derived(s !== null && JSON.stringify(s) !== saved)

  function take(x: S['ServerSettings']) {
    s = full(x)
    saved = JSON.stringify(x)
  }
  attempt(async () => {
    take(await ok(api.GET('/api/v1/settings')))
    geoip = await ok(api.GET('/api/v1/geoip'))
  })

  async function save(e: SubmitEvent) {
    e.preventDefault()
    const body = $state.snapshot(s) as S['ServerSettings']
    await attempt(async () => {
      take(await ok(api.PUT('/api/v1/settings', { body })))
      await live.refresh()
    }, t('saved'))
  }
  async function install(work: () => Promise<S['GeoIpStatus']>) {
    busy = true
    await attempt(async () => (geoip = await work()), t('geoip.installed'))
    busy = false
  }
</script>

{#if s}
  <form class="grid gap-5" onsubmit={save}>
    <section class="panel grid gap-4 p-4 sm:grid-cols-2">
      <Field label={t('name')}>
        <input class="input" bind:value={s.name} required maxlength="60" />
      </Field>
      <Field label={t('server.url')} hint={t('server.url_hint')}>
        <input
          class="input"
          type="url"
          bind:value={s.public_url}
          placeholder="https://radio.example.com"
        />
      </Field>
      <Field label={t('server.proxies')} hint={t('server.proxies_hint')} class="sm:col-span-2">
        <input
          class="input font-mono"
          placeholder="192.168.1.10, 172.16.0.0/12"
          value={s.trusted_proxies.join(', ')}
          onchange={(e) =>
            (s!.trusted_proxies = e.currentTarget.value.split(/[\s,;]+/).filter(Boolean))}
        />
      </Field>
    </section>
    <section class="panel grid gap-4 p-4">
      <div>
        <h2>{t('server.panel')}</h2>
        <p class="hint">{t('server.panel_hint')}</p>
      </div>
      <Policy bind:policy={s.panel_access} />
    </section>
    <section class="panel grid gap-3 p-4">
      <h2>{t('geoip')}</h2>
      <p class="hint">{t('geoip.help')}</p>
      <p>
        {#if geoip?.database}
          {geoip.database.database} · {dateTime(geoip.database.built_at)}
        {:else if geoip}{t('geoip.none')}{/if}
      </p>
      <div class="flex flex-wrap gap-2">
        <button
          type="button"
          class="btn"
          disabled={busy}
          onclick={() => install(() => ok(api.POST('/api/v1/geoip/download')))}
        >
          <Download size={18} />{t('geoip.download')}
        </button>
        <label class="btn focus-within:outline-2 focus-within:outline-accent">
          <Upload size={18} />{t('geoip.upload')}
          <input
            type="file"
            accept=".mmdb"
            class="sr-only"
            disabled={busy}
            onchange={(e) => {
              const file = e.currentTarget.files?.[0]
              if (file) install(() => send('PUT', '/api/v1/geoip', file))
              e.currentTarget.value = ''
            }}
          />
        </label>
      </div>
      <Check label={t('geoip.auto')} bind:checked={s.geoip_download} />
      <p class="hint">
        <a class="underline" href="https://db-ip.com" target="_blank" rel="noreferrer">
          IP Geolocation by DB-IP
        </a>
      </p>
    </section>
    <section class="panel grid gap-4 p-4 sm:grid-cols-2">
      <Field label={t('server.backups')} hint={t('server.backups_hint')}>
        <input class="input" type="number" min="0" max="365" required bind:value={s.keep_backups} />
      </Field>
      <Field label={t('server.days')} hint={t('server.days_hint')}>
        <input class="input" type="number" min="1" max="3650" required bind:value={s.keep_days} />
      </Field>
    </section>
    <SaveBar {changed} ondiscard={() => (s = JSON.parse(saved))} />
  </form>
{/if}

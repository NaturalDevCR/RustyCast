<script lang="ts">
  import { Plus } from '@lucide/svelte'
  import { api, ok, type S } from '../../lib/api'
  import { dateTime } from '../../lib/format'
  import { t } from '../../lib/i18n.svelte'
  import { attempt, toasts } from '../../lib/toast.svelte'
  import { ask } from '../../ui/ask.svelte'
  import Check from '../../ui/Check.svelte'
  import Copy from '../../ui/Copy.svelte'
  import Dialog from '../../ui/Dialog.svelte'
  import Empty from '../../ui/Empty.svelte'
  import Field from '../../ui/Field.svelte'

  const EVENTS: S['WebhookEvent'][] = [
    'track_changed',
    'station_state',
    'request_received',
    'wish_received',
    'alert',
  ]
  type Draft = {
    id: number | null
    name: string
    url: string
    events: S['WebhookEvent'][]
    enabled: boolean
    secret: string
  }
  let list = $state.raw<S['Webhook'][] | null>(null)
  let open = $state<Draft | null>(null)

  const load = () => attempt(async () => (list = await ok(api.GET('/api/v1/webhooks'))))
  load()

  async function save(e: SubmitEvent) {
    e.preventDefault()
    const { id, name, url, events, enabled } = $state.snapshot(open)!
    const body = { name, url, events, enabled }
    await attempt(async () => {
      if (id === null) {
        const created = await ok(api.POST('/api/v1/webhooks', { body }))
        // Show the secret, which the receiver needs.
        open = { ...body, id: created.id, secret: created.secret }
      } else {
        await ok(api.PUT('/api/v1/webhooks/{webhook}', { params: { path: { webhook: id } }, body }))
        open = null
      }
      await load()
    }, t('saved'))
  }
  async function remove() {
    if (!(await ask(t('webhook.delete_ask', { name: open!.name }), t('delete')))) return
    const params = { path: { webhook: open!.id! } }
    await attempt(async () => {
      await ok(api.DELETE('/api/v1/webhooks/{webhook}', { params }))
      open = null
      await load()
    })
  }
  const test = (webhook: number) =>
    attempt(async () => {
      const params = { path: { webhook } }
      const result = await ok(api.POST('/api/v1/webhooks/{webhook}/test', { params }))
      toasts.show(`${t('webhook.test')}: ${result.status}`, !result.ok)
      await load()
    })
</script>

<div class="flex flex-wrap items-center justify-between gap-3">
  <p class="hint max-w-prose">{t('webhooks.help')}</p>
  <button
    class="btn btn-primary"
    onclick={() =>
      (open = {
        id: null,
        name: '',
        url: 'https://',
        events: ['track_changed'],
        enabled: true,
        secret: '',
      })}
  >
    <Plus size={18} />{t('webhook.new')}
  </button>
</div>
<ul class="panel">
  {#each list ?? [] as w (w.id)}
    <li class="flex flex-wrap items-center gap-3 border-b border-line px-4 py-2 last:border-0">
      <button
        class="min-w-0 grow basis-60 text-left"
        onclick={() =>
          (open = {
            id: w.id,
            name: w.name,
            url: w.url,
            events: [...w.events],
            enabled: w.enabled,
            secret: w.secret,
          })}
      >
        <span class="font-medium underline underline-offset-2">{w.name}</span>
        {#if !w.enabled}<span class="tag">{t('disabled')}</span>{/if}
        <span class="hint block truncate">{w.url}</span>
      </button>
      <span class="num hint">{w.last_status ?? ''} {w.last_at ? dateTime(w.last_at) : ''}</span>
      <button class="btn" onclick={() => test(w.id)}>{t('webhook.test')}</button>
    </li>
  {:else}
    {#if list}<li><Empty text={t('webhooks.empty')} /></li>{/if}
  {/each}
</ul>
{#if open}
  <Dialog title={open.id === null ? t('webhook.new') : open.name} onclose={() => (open = null)}>
    <form id="webhook" class="grid gap-4" onsubmit={save}>
      <Field label={t('name')}>
        <input class="input" bind:value={open.name} required maxlength="60" />
      </Field>
      <Field label="URL"><input class="input" type="url" bind:value={open.url} required /></Field>
      <fieldset>
        <legend class="label">{t('webhook.events')}</legend>
        {#each EVENTS as e (e)}
          <Check
            label={t(`event.${e}`)}
            bind:checked={
              () => open!.events.includes(e),
              (on) =>
                (open!.events = on ? [...open!.events, e] : open!.events.filter((x) => x !== e))
            }
          />
        {/each}
      </fieldset>
      <Check label={t('enabled')} bind:checked={open.enabled} />
      {#if open.secret}
        <Field label={t('webhook.secret')} hint={t('webhook.secret_hint')}>
          <Copy value={open.secret} label={t('webhook.secret')} />
        </Field>
      {/if}
    </form>
    {#snippet footer()}
      {#if open?.id != null}
        <button class="btn btn-bad mr-auto" onclick={remove}>{t('delete')}</button>
      {/if}
      <button class="btn btn-primary" form="webhook" disabled={!open?.events.length}>
        {t('save')}
      </button>
    {/snippet}
  </Dialog>
{/if}

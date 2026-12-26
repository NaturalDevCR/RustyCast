<script lang="ts">
  import { Plus, Trash2 } from '@lucide/svelte'
  import { api, ok, type S } from '../../lib/api'
  import { dateTime } from '../../lib/format'
  import { t } from '../../lib/i18n.svelte'
  import { attempt } from '../../lib/toast.svelte'
  import { ask } from '../../ui/ask.svelte'
  import Copy from '../../ui/Copy.svelte'
  import Dialog from '../../ui/Dialog.svelte'
  import Empty from '../../ui/Empty.svelte'
  import Field from '../../ui/Field.svelte'
  import RoleFields from './RoleFields.svelte'

  let list = $state.raw<S['ApiKey'][] | null>(null)
  let open = $state<{ name: string; role: S['Role']; stations: number[] | null } | null>(null)
  let secret = $state<string | null>(null)

  const load = () => attempt(async () => (list = await ok(api.GET('/api/v1/api-keys'))))
  load()

  async function create(e: SubmitEvent) {
    e.preventDefault()
    const body = $state.snapshot(open)!
    await attempt(async () => {
      secret = (await ok(api.POST('/api/v1/api-keys', { body }))).key
      open = null
      await load()
    })
  }
  async function remove(k: S['ApiKey']) {
    if (!(await ask(t('key.delete_ask', { name: k.name }), t('delete')))) return
    const params = { path: { key: k.id } }
    await attempt(async () => {
      await ok(api.DELETE('/api/v1/api-keys/{key}', { params }))
      await load()
    })
  }
</script>

<div class="flex flex-wrap items-center justify-between gap-3">
  <p class="hint max-w-prose">{t('keys.help')}</p>
  <button
    class="btn btn-primary"
    onclick={() => (open = { name: '', role: 'operator', stations: null })}
  >
    <Plus size={18} />{t('key.new')}
  </button>
</div>
<div class="panel overflow-x-auto">
  {#if list?.length}
    <table class="table">
      <thead>
        <tr>
          <th>{t('name')}</th><th>{t('role')}</th><th>{t('key')}</th><th>{t('key.last')}</th><th
          ></th>
        </tr>
      </thead>
      <tbody>
        {#each list as k (k.id)}
          <tr>
            <td class="font-medium">{k.name}</td>
            <td>{t(`role.${k.role}`)}</td>
            <td class="font-mono text-sm">{k.hint}…</td>
            <td class="num text-soft">{dateTime(k.last_used)}</td>
            <td class="w-0">
              <button
                class="icon-btn"
                aria-label="{t('delete')}: {k.name}"
                onclick={() => remove(k)}
              >
                <Trash2 size={18} />
              </button>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  {:else if list}<Empty text={t('keys.empty')} />{/if}
</div>
{#if open}
  <Dialog title={t('key.new')} onclose={() => (open = null)}>
    <form class="grid gap-4" onsubmit={create}>
      <Field label={t('name')} hint={t('key.name_hint')}>
        <input class="input" bind:value={open.name} required maxlength="60" />
      </Field>
      <RoleFields bind:role={open.role} bind:stations={open.stations} />
      <button class="btn btn-primary justify-self-end">{t('create')}</button>
    </form>
  </Dialog>
{/if}
{#if secret}
  <Dialog title={t('key.new')} onclose={() => (secret = null)}>
    <p>{t('key.once')}</p>
    <Copy value={secret} label={t('key')} />
  </Dialog>
{/if}

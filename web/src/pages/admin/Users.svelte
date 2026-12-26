<script lang="ts">
  import { KeyRound, Plus } from '@lucide/svelte'
  import { api, ok, type S } from '../../lib/api'
  import { dateTime } from '../../lib/format'
  import { t } from '../../lib/i18n.svelte'
  import { live } from '../../lib/live.svelte'
  import { attempt } from '../../lib/toast.svelte'
  import { ask } from '../../ui/ask.svelte'
  import Dialog from '../../ui/Dialog.svelte'
  import Field from '../../ui/Field.svelte'
  import RoleFields from './RoleFields.svelte'

  let list = $state.raw<S['User'][]>([])
  let open = $state<
    ({ id: number | null; password: string } & Omit<S['NewUser'], 'password'>) | null
  >(null)
  let own = $state(false)
  let current = $state('')
  let fresh = $state('')

  const load = () => attempt(async () => (list = await ok(api.GET('/api/v1/users'))))
  load()

  async function save(e: SubmitEvent) {
    e.preventDefault()
    const { id, name, password, role } = $state.snapshot(open)!
    const stations = role === 'admin' ? null : (open!.stations ?? null)
    await attempt(async () => {
      if (id === null) {
        await ok(api.POST('/api/v1/users', { body: { name, password, role, stations } }))
      } else {
        const params = { path: { user: id } }
        const body = { name, password: password || null, role, stations }
        await ok(api.PUT('/api/v1/users/{user}', { params, body }))
      }
      open = null
      await load()
    }, t('saved'))
  }
  async function remove() {
    const user = open!.id!
    if (!(await ask(t('user.delete_ask', { name: open!.name }), t('delete')))) return
    await attempt(async () => {
      await ok(api.DELETE('/api/v1/users/{user}', { params: { path: { user } } }))
      open = null
      await load()
    })
  }
  async function change(e: SubmitEvent) {
    e.preventDefault()
    const body = { current, new: fresh }
    await attempt(async () => {
      await ok(api.PUT('/api/v1/password', { body }))
      own = false
    }, t('saved'))
  }
  const names = (ids: number[] | null | undefined) =>
    ids ? ids.map((id) => live.stations.get(id)?.name ?? id).join(', ') : t('stations.all')
</script>

<div class="flex flex-wrap justify-end gap-2">
  <button class="btn" onclick={() => ((current = fresh = ''), (own = true))}>
    <KeyRound size={18} />{t('user.own_password')}
  </button>
  <button
    class="btn btn-primary"
    onclick={() => (open = { id: null, name: '', password: '', role: 'operator', stations: null })}
  >
    <Plus size={18} />{t('user.new')}
  </button>
</div>
<div class="panel overflow-x-auto">
  <table class="table">
    <thead>
      <tr>
        <th>{t('user.name')}</th><th>{t('role')}</th><th>{t('stations')}</th><th>
          {t('user.last_login')}
        </th>
      </tr>
    </thead>
    <tbody>
      {#each list as u (u.id)}
        <tr>
          <td>
            <button
              class="font-medium underline underline-offset-2"
              onclick={() =>
                (open = {
                  id: u.id,
                  name: u.name,
                  password: '',
                  role: u.role,
                  stations: u.stations ?? null,
                })}
            >
              {u.name}
            </button>
          </td>
          <td>{t(`role.${u.role}`)}</td>
          <td>{names(u.stations)}</td>
          <td class="num text-soft">{dateTime(u.last_login)}</td>
        </tr>
      {/each}
    </tbody>
  </table>
</div>

{#if open}
  <Dialog title={open.id === null ? t('user.new') : open.name} onclose={() => (open = null)}>
    <form id="user" class="grid gap-4" onsubmit={save}>
      <Field label={t('user.name')}>
        <input class="input" bind:value={open.name} required maxlength="60" autocomplete="off" />
      </Field>
      <Field
        label={t('user.password')}
        hint={t(open.id === null ? 'user.password_hint' : 'user.password_keep')}
      >
        <input
          class="input"
          type="password"
          bind:value={open.password}
          required={open.id === null}
          minlength="8"
          autocomplete="new-password"
        />
      </Field>
      <RoleFields
        bind:role={open.role}
        bind:stations={() => open!.stations ?? null, (v) => (open!.stations = v)}
      />
    </form>
    {#snippet footer()}
      {#if open?.id != null}
        <button class="btn btn-bad mr-auto" onclick={remove}>{t('delete')}</button>
      {/if}
      <button class="btn btn-primary" form="user">{t('save')}</button>
    {/snippet}
  </Dialog>
{/if}
{#if own}
  <Dialog title={t('user.own_password')} onclose={() => (own = false)}>
    <form class="grid gap-4" onsubmit={change}>
      <Field label={t('user.current')}>
        <input
          class="input"
          type="password"
          bind:value={current}
          required
          autocomplete="current-password"
        />
      </Field>
      <Field label={t('user.new_password')} hint={t('user.password_hint')}>
        <input
          class="input"
          type="password"
          bind:value={fresh}
          required
          minlength="8"
          autocomplete="new-password"
        />
      </Field>
      <button class="btn btn-primary justify-self-end">{t('save')}</button>
    </form>
  </Dialog>
{/if}

<script lang="ts">
  import { api, ok, type S } from '../../lib/api'
  import { dateTime } from '../../lib/format'
  import { has, t } from '../../lib/i18n.svelte'
  import { attempt } from '../../lib/toast.svelte'

  const LIMIT = 100
  let list = $state.raw<S['AuditEntry'][]>([])
  let more = $state(false)
  const load = () =>
    attempt(async () => {
      const query = { before: list.at(-1)?.id, limit: LIMIT }
      const page = await ok(api.GET('/api/v1/audit', { params: { query } }))
      list = [...list, ...page]
      more = page.length === LIMIT
    })
  load()

  const action = (name: string) => {
    const key = `action.${name}`
    return has(key) ? t(key) : name
  }
  const detail = (text: string) =>
    text.replace(/^(\d+) tracks(?=$| → )/, (_, n: string) => t('tracks.n', { n }))
</script>

<p class="hint">{t('audit.help')}</p>
<div class="panel overflow-x-auto">
  <table class="table">
    <thead>
      <tr>
        <th>{t('time')}</th><th>{t('user.name')}</th><th>{t('audit.action')}</th><th>
          {t('audit.detail')}
        </th><th>IP</th>
      </tr>
    </thead>
    <tbody>
      {#each list as a (a.id)}
        <tr>
          <td class="num whitespace-nowrap text-soft">{dateTime(a.at)}</td>
          <td>{a.actor}</td>
          <td title={a.action}>{action(a.action)}</td>
          <td class="max-w-md truncate" title={detail(a.detail)}>{detail(a.detail)}</td>
          <td class="num text-soft">{a.ip}</td>
        </tr>
      {/each}
    </tbody>
  </table>
</div>
{#if more}<button class="btn justify-self-center" onclick={load}>{t('more')}</button>{/if}

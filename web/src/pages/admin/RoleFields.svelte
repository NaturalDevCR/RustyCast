<script lang="ts">
  import type { S } from '../../lib/api'
  import { t } from '../../lib/i18n.svelte'
  import { live } from '../../lib/live.svelte'
  import Check from '../../ui/Check.svelte'
  import Field from '../../ui/Field.svelte'

  let {
    role = $bindable(),
    stations = $bindable(),
  }: { role: S['Role']; stations: number[] | null } = $props()
</script>

<Field label={t('role')} hint={t(`role.${role}.help`)}>
  <select class="input" bind:value={role}>
    {#each ['viewer', 'operator', 'manager', 'admin'] as const as r (r)}
      <option value={r}>{t(`role.${r}`)}</option>
    {/each}
  </select>
</Field>
{#if role !== 'admin'}
  <fieldset>
    <legend class="label">{t('stations')}</legend>
    <Check
      label={t('stations.all')}
      bind:checked={
        () => stations === null, (all) => (stations = all ? null : live.list.map((s) => s.id))
      }
    />
    {#if stations}
      {#each live.list as s (s.id)}
        <div class="pl-6">
          <Check
            label={s.name}
            bind:checked={
              () => stations!.includes(s.id),
              (on) => (stations = on ? [...stations!, s.id] : stations!.filter((x) => x !== s.id))
            }
          />
        </div>
      {/each}
    {/if}
  </fieldset>
{/if}

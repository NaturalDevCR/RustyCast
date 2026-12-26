<script lang="ts">
  import { X } from '@lucide/svelte'
  import type { S } from '../lib/api'
  import { countryName } from '../lib/format'
  import { t } from '../lib/i18n.svelte'
  import Check from './Check.svelte'
  import Field from './Field.svelte'

  let { policy = $bindable() }: { policy: S['AccessPolicy'] } = $props()

  const CODES =
    'AD AE AF AG AI AL AM AO AR AS AT AU AW AZ BA BB BD BE BF BG BH BI BJ BM BN BO BR BS BT BW BY BZ CA CD CF CG CH CI CK CL CM CN CO CR CU CV CW CY CZ DE DJ DK DM DO DZ EC EE EG ER ES ET FI FJ FM FO FR GA GB GD GE GF GG GH GI GL GM GN GP GQ GR GT GU GW GY HK HN HR HT HU ID IE IL IM IN IQ IR IS IT JE JM JO JP KE KG KH KI KM KN KP KR KW KY KZ LA LB LC LI LK LR LS LT LU LV LY MA MC MD ME MG MH MK ML MM MN MO MP MQ MR MS MT MU MV MW MX MY MZ NA NC NE NG NI NL NO NP NR NU NZ OM PA PE PF PG PH PK PL PM PR PS PT PW PY QA RE RO RS RU RW SA SB SC SD SE SG SI SK SL SM SN SO SR SS ST SV SX SY SZ TC TD TG TH TJ TL TM TN TO TR TT TV TW TZ UA UG US UY UZ VA VC VE VG VI VN VU WF WS XK YE YT ZA ZM ZW'.split(
      ' ',
    )
  const names = $derived(
    CODES.map((c) => [c, countryName(c)] as const).sort((a, b) => a[1].localeCompare(b[1])),
  )
  const lines = (text: string) =>
    text
      .split(/[\n,;]+/)
      .map((x) => x.trim())
      .filter(Boolean)
</script>

<div class="grid gap-4 sm:grid-cols-2">
  <Field label={t('policy.allow')} hint={t('policy.networks')}>
    <textarea
      class="input font-mono text-sm"
      spellcheck="false"
      value={(policy.allow ?? []).join('\n')}
      onchange={(e) => (policy.allow = lines(e.currentTarget.value))}></textarea>
  </Field>
  <Field label={t('policy.block')} hint={t('policy.networks')}>
    <textarea
      class="input font-mono text-sm"
      spellcheck="false"
      value={(policy.block ?? []).join('\n')}
      onchange={(e) => (policy.block = lines(e.currentTarget.value))}></textarea>
  </Field>
</div>
<Check
  label={t('policy.exclusive')}
  hint={t('policy.exclusive_hint')}
  bind:checked={() => policy.exclusive ?? false, (v) => (policy.exclusive = v)}
/>
{#if !policy.exclusive}
  <Field label={t('policy.countries')} hint={t('policy.countries_hint')}>
    <select class="input" bind:value={policy.country_mode}>
      <option value="off">{t('policy.off')}</option>
      <option value="allow">{t('policy.only')}</option>
      <option value="block">{t('policy.except')}</option>
    </select>
  </Field>
  {#if policy.country_mode !== 'off'}
    <div class="grid gap-2">
      <div class="flex flex-wrap gap-2">
        {#each policy.countries ?? [] as code (code)}
          <span class="flex items-center rounded-md border border-line bg-raised pl-3">
            {countryName(code)}
            <button
              type="button"
              class="icon-btn"
              aria-label="{t('remove')}: {countryName(code)}"
              onclick={() => (policy.countries = policy.countries?.filter((c) => c !== code))}
            >
              <X size={16} />
            </button>
          </span>
        {/each}
      </div>
      <select
        class="input"
        aria-label={t('policy.add_country')}
        value=""
        onchange={(e) => {
          policy.countries = [...(policy.countries ?? []), e.currentTarget.value]
          e.currentTarget.value = ''
        }}
      >
        <option value="" disabled>{t('policy.add_country')}</option>
        {#each names as [code, name] (code)}
          {#if !policy.countries?.includes(code)}<option value={code}>{name}</option>{/if}
        {/each}
      </select>
    </div>
  {/if}
{/if}

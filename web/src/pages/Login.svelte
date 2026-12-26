<script lang="ts">
  import { api, ok } from '../lib/api'
  import { lang, t } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { attempt } from '../lib/toast.svelte'
  import Field from '../ui/Field.svelte'

  const setup = $derived(live.status?.setup_needed ?? false)
  let code = $state('')
  let name = $state('')
  let password = $state('')
  let busy = $state(false)

  async function submit(e: SubmitEvent) {
    e.preventDefault()
    busy = true
    const body = { name, password }
    await attempt(async () => {
      if (setup) await ok(api.POST('/api/v1/setup', { body: { code, ...body } }))
      else await ok(api.POST('/api/v1/login', { body }))
      await live.refresh()
    })
    busy = false
  }
</script>

<main class="grid min-h-dvh place-items-center p-4">
  <form class="panel grid w-full max-w-sm gap-4 p-7 shadow-float!" onsubmit={submit}>
    <div class="mb-1 grid gap-4">
      <img src="/icon.svg" alt="" class="size-12" />
      <h1>{live.status?.name}</h1>
    </div>
    {#if setup}
      <p class="text-soft">{t('setup.intro')}</p>
      <Field label={t('setup.code')} hint={t('setup.code_hint')}>
        <input class="input font-mono uppercase" bind:value={code} required autocomplete="off" />
      </Field>
    {/if}
    <Field label={t('user.name')}>
      <input class="input" bind:value={name} required autocomplete="username" />
    </Field>
    <Field label={t('user.password')} hint={setup ? t('user.password_hint') : undefined}>
      <input
        class="input"
        type="password"
        bind:value={password}
        required
        minlength={setup ? 8 : undefined}
        autocomplete={setup ? 'new-password' : 'current-password'}
      />
    </Field>
    <button class="btn btn-primary min-h-11!" disabled={busy}>
      {t(setup ? 'setup.submit' : 'login')}
    </button>
    <button
      type="button"
      class="justify-self-center text-sm text-soft underline"
      onclick={() => lang.set(lang.code === 'es' ? 'en' : 'es')}
    >
      {lang.code === 'es' ? 'English' : 'Español'}
    </button>
  </form>
</main>

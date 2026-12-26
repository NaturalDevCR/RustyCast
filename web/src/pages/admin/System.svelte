<script lang="ts">
  import { api, ok, type S } from '../../lib/api'
  import { bytes, dateTime, span } from '../../lib/format'
  import { t } from '../../lib/i18n.svelte'
  import { attempt } from '../../lib/toast.svelte'

  let info = $state.raw<S['SystemInfo'] | null>(null)
  let load = $state<number | null>(null)

  $effect(() => {
    let last: { at: number; cpu: number } | null = null
    const read = async () => {
      const x = await ok(api.GET('/api/v1/system'))
      const at = performance.now() / 1000
      if (last && x.cpu_seconds != null)
        load = (x.cpu_seconds - last.cpu) / (at - last.at) / x.cores
      if (x.cpu_seconds != null) last = { at, cpu: x.cpu_seconds }
      info = x
    }
    attempt(read)
    const timer = setInterval(() => read().catch(() => {}), 5000)
    return () => clearInterval(timer)
  })
</script>

{#snippet disk(name: string, d: S['Disk'])}
  <div class="grid gap-1 p-4">
    <dt class="label">{name}</dt>
    <dd>
      {#if d.total}
        {const used = $derived(1 - (d.free ?? 0) / d.total)}
        <span class="num text-lg">{t('system.free', { n: bytes(d.free) })}</span>
        <span class="mt-1 block h-2 overflow-hidden rounded-full bg-line">
          <span
            class="block h-full {used > 0.9 ? 'bg-bad' : 'bg-accent'}"
            style:width="{used * 100}%"
          ></span>
        </span>
      {/if}
      <span class="hint break-all">{d.path}</span>
    </dd>
  </div>
{/snippet}
{#snippet fact(name: string, value: string | number)}
  <div class="p-4">
    <dt class="label">{name}</dt>
    <dd class="num text-lg">{value}</dd>
  </div>
{/snippet}
{#if info}
  <dl class="panel grid sm:grid-cols-2 lg:grid-cols-4">
    {@render fact(t('system.version'), info.version)}
    {@render fact(t('system.uptime'), span(Date.now() / 1000 - info.started_at))}
    {@render fact(t('listeners'), info.listeners)}
    {@render fact(
      t('system.cpu'),
      load === null
        ? info.cpu_seconds == null
          ? '–'
          : '…'
        : `${(load * 100).toFixed(1)} % · ${info.cores}`,
    )}
    {@render fact(t('system.memory'), bytes(info.memory))}
    {@render fact(t('system.database'), bytes(info.database_bytes))}
    {@render fact(t('system.platform'), info.platform)}
    {@render fact('FFmpeg', t(info.ffmpeg ? 'system.ffmpeg' : 'system.no_ffmpeg'))}
    <div class="sm:col-span-2">{@render disk(t('system.media'), info.media)}</div>
    <div class="sm:col-span-2">{@render disk(t('system.data'), info.data)}</div>
  </dl>
  <p class="hint">
    {t('system.started', { time: dateTime(info.started_at) })} ·
    <a class="underline" href="/api/v1/openapi.json" target="_blank">OpenAPI</a> ·
    <a class="underline" href="https://github.com/NaturalDevCR/RustyCast" target="_blank">GitHub</a>
  </p>
{/if}

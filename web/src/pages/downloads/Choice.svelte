<script lang="ts">
  import { ExternalLink } from '@lucide/svelte'
  import { api, ok, type S } from '../../lib/api'
  import { clock, song } from '../../lib/format'
  import { t } from '../../lib/i18n.svelte'
  import { attempt } from '../../lib/toast.svelte'

  let { download: d, onchosen }: { download: S['Download']; onchosen: () => void } = $props()

  const id = $props.id()
  let link = $state('')
  let sending = $state(false)
  async function choose(body: S['Answer']) {
    if (sending) return
    sending = true
    const params = { path: { download: d.id } }
    const worked = await attempt(() =>
      ok(api.POST('/api/v1/downloads/{download}/choose', { params, body })),
    )
    sending = false
    if (worked) onchosen()
  }
  function send(e: SubmitEvent) {
    e.preventDefault()
    if (link.trim()) choose({ link: link.trim() })
  }
</script>

<div class="grid basis-full gap-2 pb-2">
  {#if d.candidates.length}
    <ul class="grid gap-1">
      {#each d.candidates as c, i (c.id)}
        <li class="flex flex-wrap items-center gap-x-3 gap-y-1 rounded-lg bg-line/40 px-3 py-2">
          <div class="min-w-0 grow basis-40">
            <p class="break-words">{c.title}</p>
            <p class="hint break-words">
              {[c.artist, c.album].filter(Boolean).join(' · ')}
            </p>
          </div>
          <span class="num hint">{clock(c.duration)}</span>
          <a
            class="icon-btn"
            href={c.url}
            target="_blank"
            rel="noopener noreferrer"
            title={t('downloads.listen')}
            aria-label="{t('downloads.listen')}: {song(c)}"
          >
            <ExternalLink size={18} />
          </a>
          <button
            class="btn"
            onclick={() => choose({ candidate: i })}
            aria-label="{t('downloads.this')}: {song(c)}"
          >
            {t('downloads.this')}
          </button>
        </li>
      {/each}
    </ul>
  {/if}
  <form class="flex flex-wrap items-end gap-2" onsubmit={send}>
    <label class="grid grow basis-56 gap-1" for="{id}-link">
      <span class="label">{t('downloads.answer')}</span>
      <input
        id="{id}-link"
        class="input"
        type="text"
        bind:value={link}
        placeholder="https://youtu.be/…"
        autocomplete="off"
        autocapitalize="off"
        spellcheck="false"
        maxlength="2000"
      />
    </label>
    <button class="btn" aria-disabled={!link.trim() || sending}>{t('downloads.use')}</button>
  </form>
</div>

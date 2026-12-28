<script lang="ts">
  import { lang, t } from '../lib/i18n.svelte'
  import { keyName } from '../lib/keys'

  /** Tempo, key and energy of a song in one line. Without any of them, nothing is there. */
  let {
    song,
    class: extra = '',
  }: {
    song: { bpm?: number | null; key?: string | null; energy?: number | null }
    class?: string
  } = $props()
</script>

{#if song.bpm != null || song.key || song.energy != null}
  <span class="num {extra}">
    {#if song.bpm != null}<span class="whitespace-nowrap">{Math.round(song.bpm)} BPM</span>{/if}
    {#if song.bpm != null && song.key}·{/if}
    {#if song.key}
      <span class="whitespace-nowrap" title={t('track.key')}>
        {song.key} ({keyName(song.key, lang.code)})
      </span>
    {/if}
    {#if song.energy != null}
      {#if song.bpm != null || song.key}·{/if}
      <span class="whitespace-nowrap">{t('track.energy')} {Math.round(song.energy)}</span>
    {/if}
  </span>
{/if}

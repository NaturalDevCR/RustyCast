<script lang="ts">
  import { t, type Key } from '../lib/i18n.svelte'

  let {
    value = $bindable(),
    numbered = true,
    label = t('names.label'),
    onpiece,
  }: {
    value: string
    /** Whether the songs have an order that can be part of their names. */
    numbered?: boolean
    label?: string
    /** A button has changed it. */
    onpiece?: () => void
  } = $props()

  const PIECES: [string, Key][] = [
    ['{n}', 'names.number'],
    ['{artist}', 'track.artist'],
    ['{title}', 'track.title'],
    ['{album}', 'track.album'],
    ['{year}', 'track.year'],
  ]
  const pieces = $derived(PIECES.filter(([piece]) => numbered || piece !== '{n}'))
  const id = $props.id()
  let input: HTMLInputElement

  /** Where the cursor is, or instead of what is selected. */
  function insert(piece: string) {
    const end = input.value.length
    input.setRangeText(piece, input.selectionStart ?? end, input.selectionEnd ?? end, 'end')
    value = input.value
    input.focus()
    onpiece?.()
  }
</script>

<div class="grid content-start gap-1">
  <label class="label" for="{id}-names">{label}</label>
  <input
    id="{id}-names"
    class="input"
    type="text"
    bind:this={input}
    bind:value
    aria-describedby="{id}-help"
    autocomplete="off"
    autocapitalize="off"
    spellcheck="false"
    maxlength="200"
  />
  <div class="flex flex-wrap gap-1">
    {#each pieces as [piece, name] (piece)}
      <button
        type="button"
        class="btn"
        aria-label={t('names.insert', { piece: t(name) })}
        onclick={() => insert(piece)}
      >
        {t(name)}
      </button>
    {/each}
  </div>
  <span class="hint" id="{id}-help">{t('names.help')}</span>
</div>

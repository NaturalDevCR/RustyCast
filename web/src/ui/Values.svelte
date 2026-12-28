<script lang="ts">
  import { Plus, X } from '@lucide/svelte'
  import { t } from '../lib/i18n.svelte'

  /** Several values of one kind: chosen from a list, or written with suggestions. */
  let {
    values,
    label,
    options,
    suggest,
    readonly = false,
    onchange,
  }: {
    values: string[]
    label: string
    options?: { value: string; label: string }[]
    suggest?: (text: string) => Promise<string[]>
    readonly?: boolean
    onchange: (values: string[]) => void
  } = $props()

  const id = $props.id()
  let text = $state('')
  let suggestions = $state.raw<string[]>([])
  let asked = 0

  const show = (value: string) => options?.find((o) => o.value === value)?.label ?? value
  function add(value: string) {
    if (!values.includes(value)) onchange([...values, value])
  }
  function write() {
    const typed = text.trim()
    text = ''
    // As it is written everywhere else.
    const value = suggestions.find((s) => s.toLowerCase() === typed.toLowerCase()) ?? typed
    if (value) add(value)
  }
  async function look() {
    const now = ++asked
    const found = await suggest?.(text).catch(() => [])
    if (now === asked) suggestions = found ?? []
  }
</script>

<div class="flex grow flex-wrap items-center gap-2">
  {#each values as value (value)}
    <span class="flex min-h-9 items-center gap-1 rounded-lg border border-line bg-raised pl-3">
      <span class="break-words">{show(value)}</span>
      {#if readonly}<span class="w-2"></span>{:else}
        <button
          type="button"
          class="icon-btn size-8!"
          aria-label="{t('remove')}: {show(value)}"
          onclick={() => onchange(values.filter((v) => v !== value))}
        >
          <X size={14} />
        </button>
      {/if}
    </span>
  {/each}
  {#if readonly}
    <!-- Nothing to add. -->
  {:else if options}
    <select
      class="input w-44!"
      aria-label={label}
      value="-"
      onchange={(e) => {
        add(e.currentTarget.value)
        e.currentTarget.value = '-'
      }}
    >
      <option value="-" disabled>{t('add')}…</option>
      {#each options.filter((o) => !values.includes(o.value)) as o (o.value)}
        <option value={o.value}>{o.label}</option>
      {/each}
    </select>
  {:else}
    <span class="flex items-center gap-1">
      <input
        class="input w-44!"
        list="{id}-values"
        maxlength="200"
        aria-label={label}
        placeholder="{t('add')}…"
        bind:value={text}
        onfocus={look}
        oninput={look}
        onchange={write}
        onkeydown={(e) => {
          if (e.key !== 'Enter') return
          // Not the whole form.
          e.preventDefault()
          write()
        }}
      />
      <button type="button" class="icon-btn" aria-label="{t('add')}: {label}" onclick={write}>
        <Plus size={16} />
      </button>
    </span>
    <datalist id="{id}-values">
      {#each suggestions as s (s)}<option value={s}></option>{/each}
    </datalist>
  {/if}
</div>

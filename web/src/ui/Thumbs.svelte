<script lang="ts" module>
  let pending = $state(false)
</script>

<script lang="ts">
  import { ThumbsDown, ThumbsUp } from '@lucide/svelte'
  import type { S } from '../lib/api'
  import { t } from '../lib/i18n.svelte'

  let {
    vote,
    onvote,
    song = '',
    likes,
    dislikes,
    big = false,
    disabled = false,
  }: {
    /** What this person thinks already. */
    vote?: S['Vote'] | null
    onvote: (vote: S['Vote'] | null) => unknown
    /** Which song, if there are several. */
    song?: string
    likes?: number
    dislikes?: number
    big?: boolean
    disabled?: boolean
  } = $props()
  async function rate(vote: S['Vote'] | null) {
    if (disabled || pending) return
    pending = true
    try {
      await onvote(vote)
    } finally {
      pending = false
    }
  }
  const buttons = $derived([
    { name: 'like', Icon: ThumbsUp, count: likes } as const,
    { name: 'dislike', Icon: ThumbsDown, count: dislikes } as const,
  ])
</script>

<span class="inline-flex items-center {big ? 'gap-1' : ''}" role="group" aria-label={t('votes')}>
  {#each buttons as { name, Icon, count } (name)}
    {const on = $derived(vote === name)}
    <button
      type="button"
      class="icon-btn num gap-1! {big ? 'size-11! rounded-full!' : 'w-auto! px-1.5! text-sm'} {on
        ? 'text-accent!'
        : ''}"
      {disabled}
      aria-pressed={on}
      title={t(`vote.${name}`)}
      aria-label="{t(`vote.${name}`)}{song && `: ${song}`}{count == null ? '' : ` (${count})`}"
      onclick={() => rate(on ? null : name)}
    >
      <Icon size={big ? 22 : 16} fill={on ? 'currentColor' : 'none'} />{count || ''}
    </button>
  {/each}
</span>

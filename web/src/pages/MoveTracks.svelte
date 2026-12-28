<script lang="ts">
  import { api, ok, type S } from '../lib/api'
  import { t } from '../lib/i18n.svelte'
  import { attempt } from '../lib/toast.svelte'
  import { leaf, tree } from '../lib/tree'
  import Dialog from '../ui/Dialog.svelte'
  import FolderTree from '../ui/FolderTree.svelte'

  /** Moves the files of songs to another folder. */
  let {
    tracks,
    from,
    hint,
    onclose,
    ondone,
  }: {
    tracks: number[]
    /** The folder that all of them are in, if it is the same. */
    from: string | null
    hint: string
    onclose: () => void
    ondone: () => void
  } = $props()

  let folders = $state.raw<S['Folder'][] | null>(null)
  attempt(async () => (folders = await ok(api.GET('/api/v1/folders'))))

  async function move(folder: string) {
    if (folder === from) return onclose()
    const n = tracks.length
    const done = await attempt(
      () => ok(api.POST('/api/v1/tracks/move', { body: { tracks, folder } })),
      t('library.moved', { n, folder: leaf(folder) || t('library.root') }),
    )
    if (done) onclose()
    ondone()
  }
</script>

<Dialog title={t('library.move_to')} {onclose}>
  <p class="hint">{hint}</p>
  {#if folders}<FolderTree root={tree(folders).get('')!} current={from} onpick={move} />{/if}
</Dialog>

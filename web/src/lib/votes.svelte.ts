import { SvelteMap } from 'svelte/reactivity'
import { api, ok, type S } from './api'
import { attempt } from './toast.svelte'

/** What the person who is logged in thinks about songs. */
class Votes {
  mine = new SvelteMap<number, S['Vote']>()

  async load() {
    const votes = await ok(api.GET('/api/v1/votes')).catch(() => null)
    if (!votes) return
    this.mine.clear()
    for (const id of votes.likes) this.mine.set(id, 'like')
    for (const id of votes.dislikes) this.mine.set(id, 'dislike')
  }

  /** Gives the song with its new numbers. */
  async rate(track: number, vote: S['Vote'] | null) {
    let changed: S['Track'] | null = null
    await attempt(async () => {
      const params = { path: { track } }
      changed = await ok(api.PUT('/api/v1/tracks/{track}/vote', { params, body: { vote } }))
      if (vote) this.mine.set(track, vote)
      else this.mine.delete(track)
    })
    return changed as S['Track'] | null
  }
}

export const votes = new Votes()

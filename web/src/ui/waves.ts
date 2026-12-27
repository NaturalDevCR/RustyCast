import { api, ok, type S } from '../lib/api'

export type Wave = { points: Uint8Array<ArrayBuffer>; track: S['Track'] }

const cache = new Map<number, Promise<Wave | null>>()

/** Track and waveform. Keeps the last ones, since they are shown again and again. */
export function wave(id: number, fresh = false): Promise<Wave | null> {
  if (fresh) cache.delete(id)
  let found = cache.get(id)
  if (!found) {
    found = load(id)
    cache.set(id, found)
    if (cache.size > 60) cache.delete(cache.keys().next().value!)
  }
  return found
}

async function load(id: number): Promise<Wave | null> {
  try {
    const params = { path: { track: id } }
    const track = await ok(api.GET('/api/v1/tracks/{track}', { params }))
    let points = new Uint8Array()
    // Before its analysis there is none.
    if (track.duration != null) {
      const answer = await fetch(`/api/v1/tracks/${id}/waveform`)
      if (answer.ok) points = new Uint8Array(await answer.arrayBuffer())
    }
    if (!points.length) cache.delete(id)
    return { points, track }
  } catch {
    cache.delete(id)
    return null
  }
}

/** Outline of a part of the waveform, in a box of `n` × 100. */
export function outline(points: Uint8Array, from: number, to: number, n: number): string {
  const start = Math.max(0, from) * points.length
  const step = (Math.min(1, to) * points.length - start) / n
  if (!points.length || step <= 0) return ''
  const heights = Array.from({ length: n }, (_, i) => {
    const a = Math.floor(start + i * step)
    const b = Math.max(a + 1, Math.floor(start + (i + 1) * step))
    let max = 0
    for (let k = a; k < b && k < points.length; k++) max = Math.max(max, points[k]!)
    return Math.max(1.5, (max / 255) * 48)
  })
  // One bar per step, with a gap between them.
  return heights.map((h, i) => `M${i} ${50 - h}h.62v${2 * h}h-.62z`).join('')
}

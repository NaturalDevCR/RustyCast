import { expect, test, vi } from 'vitest'

const track = vi.hoisted(() => ({ duration: null as number | null }))
vi.mock('../lib/api', () => ({
  api: { GET: async () => ({ ...track }) },
  ok: async (answer: unknown) => await answer,
}))
const { wave } = await import('./waves')

test('a song has no waveform before its analysis, and gets it afterwards', async () => {
  const fetch = vi.fn(async (_: string) => new Response(new Uint8Array([1, 2, 3])))
  vi.stubGlobal('fetch', fetch)
  expect((await wave(9))?.points).toHaveLength(0)
  expect(fetch).not.toHaveBeenCalled()

  track.duration = 14
  expect((await wave(9))?.points).toHaveLength(3)
  await wave(9)
  expect(fetch.mock.calls).toEqual([['/api/v1/tracks/9/waveform']])
})

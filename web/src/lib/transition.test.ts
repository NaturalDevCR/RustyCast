import { expect, test } from 'vitest'
import type { S } from './api'
import { changedTransition, curves, selectionText, transitionText, previewClip } from './transition'
import { texts } from './texts'
import type { t } from './i18n.svelte'

const translate: typeof t = (key, params) =>
  texts[key][0].replace(/\{(\w+)\}/g, (_, name) => String(params?.[name] ?? ''))
const selection = { energy: 7.2, target: 7.5, tempo: true, key: true, energy_fit: false }
test('a target retains the key and tempo reasons without claiming an exact fit', () => {
  const label = selectionText('harmony', selection, translate)
  expect(label).toContain('7.2')
  expect(label).toContain('7.5')
  expect(label).toMatch(/tempo/i)
  expect(label).toMatch(/key/i)
  expect(
    selectionText('queue', { ...selection, tempo: false, key: false, target: null }, translate),
  ).toBe('Queued by hand')
})
test('an on-beat start uses its actual fade time and leaves the bass intact', () => {
  const mix = {
    kind: 'on_beat' as const,
    fade_in: 0.005,
    fade_out: 0.35,
    overlap: 4,
    speed: 1,
    outgoing_speed: 1,
    bass_swap: false,
    stem_vocal: false,
    stem_bass: false,
    sound_change: false,
    sound: 'a',
    from_track: 3,
    from_time: 10,
    from_gain: 0,
    to_gain: 0,
  }
  const label = transitionText(mix, false, translate)
  expect(label).toContain('On the beat')
  expect(label).not.toContain('4 s')
  const incoming = curves(mix, true, 1)
  const outgoing = curves(mix, false, 1)
  expect(incoming.duration).toBe(0.005)
  expect(outgoing.duration).toBe(0.35)
  expect(incoming.bass).toBeNull()
  expect(incoming.gain[0]).toBe(0)
  expect(outgoing.gain[64]).toBeCloseTo(0)
  const blend = { ...mix, kind: 'blend' as const, fade_in: 4, fade_out: 4, bass_swap: true }
  expect(transitionText(blend, true, translate)).toContain('4 s')
  const stems = transitionText({ ...blend, stem_vocal: true, stem_bass: true }, false, translate)
  expect(stems).toContain('Isolated vocal fade')
  expect(stems).toContain('Isolated bass swap')
  expect(stems).not.toContain('Bass swap')
  expect(transitionText({ ...blend, outgoing_speed: 1.05 }, true, translate)).toContain(
    'Shared tempo',
  )
  expect(transitionText({ ...blend, sound_change: true }, false, translate)).toContain(
    'New sound preset',
  )
  expect(curves(blend, true, 1).bass?.[0]).toBe(-1)
  expect(curves(blend, false, 1).bass?.[64]).toBe(-1)
  expect(curves(blend, true, 1).gain[32]).toBeCloseTo(Math.SQRT1_2, 4)
})

function clip(...samples: number[]) {
  const data = new ArrayBuffer(samples.length * 4)
  const view = new DataView(data)
  samples.forEach((v, i) => view.setFloat32(i * 4, v, true))
  return data
}

test('the processed and the unprocessed sound keep their stereo image and their levels', () => {
  const { sounds, frames, gain } = previewClip(clip(0.25, -0.5, 0.125, 0.75, 1, -1, 0, 0.5))
  expect(frames).toBe(2)
  expect(sounds.air.map((x) => [...x])).toEqual([
    [0.25, 1],
    [-0.5, -1],
  ])
  expect(sounds.mix.map((x) => [...x])).toEqual([
    [0.125, 0],
    [0.75, 0.5],
  ])
  // Up to full scale nothing is turned down.
  expect(gain).toBe(1)
})

test('what the browser would clip turns both sounds down by the same amount', () => {
  expect(previewClip(clip(0.5, 0.5, 2, -1)).gain).toBe(0.5)
  expect(previewClip(clip(0.5, -2, 1, 0.1)).gain).toBe(0.5)
})

test('a damaged preview is refused', () => {
  expect(() => previewClip(clip())).toThrow()
  expect(() => previewClip(clip(0, 0))).toThrow()
  expect(() => previewClip(clip(0, NaN, 0, 0))).toThrow()
  expect(() => previewClip(new ArrayBuffer(31 * 48_000 * 16))).toThrow()
})

test('a preview notices when its transition is no longer planned like that', () => {
  const entry = (track: number, from_track: number, change = {}, match = false) =>
    ({
      track,
      cue_in: 1,
      beat_match: match,
      preview: {
        from_track,
        from_time: 100,
        speed: 1,
        fade_out: 8,
        kind: 'blend',
        sound: 'a',
        ...change,
      },
    }) as S['UpcomingTrack']
  const song = entry(3, 2)
  const before = [entry(2, 1), song, entry(4, 3)]
  expect(changedTransition(song, before, 1)).toBeNull()
  // The same a moment later, one place further up and with other rounding.
  expect(changedTransition(song, [entry(3, 2, { from_time: 100.01 })], 2)).toBeNull()
  // It is on air now.
  expect(changedTransition(song, [entry(4, 3)], 3)).toBeNull()
  // Another time, speed, kind or sound, and now with matched beats.
  for (const change of [{ from_time: 96 }, { speed: 1.01 }, { kind: 'quick' }, { sound: 'b' }])
    expect(changedTransition(song, [entry(2, 1), entry(3, 2, change)], 1)).toEqual({ index: 1 })
  expect(changedTransition(song, [entry(3, 2, {}, true)], 2)).toEqual({ index: 0 })
  // Something else comes in between.
  expect(changedTransition(song, [entry(9, 2), entry(3, 9)], 2)).toEqual({ index: 1 })
  // A jingle comes before it, or it is gone.
  expect(changedTransition(song, [{ ...song, preview: null }], 2)).toEqual({ index: -1 })
  expect(changedTransition(song, [entry(9, 2)], 2)).toEqual({ index: -1 })
})

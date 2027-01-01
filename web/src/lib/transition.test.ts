import { expect, test } from 'vitest'
import { curves, selectionText, transitionText } from './transition'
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
  expect(transitionText({ ...blend, outgoing_speed: 1.05 }, true, translate)).toContain(
    'Shared tempo',
  )
  expect(curves(blend, true, 1).bass?.[0]).toBe(-1)
  expect(curves(blend, false, 1).bass?.[64]).toBe(-1)
  expect(curves(blend, true, 1).gain[32]).toBeCloseTo(Math.SQRT1_2, 4)
})

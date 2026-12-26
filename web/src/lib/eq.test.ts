import { expect, test } from 'vitest'
import { bandDb } from './eq'

const band = (kind: 'bell' | 'low_shelf' | 'high_shelf' | 'notch', gain_db = 6) => ({
  enabled: true,
  kind,
  freq: 1000,
  gain_db,
  q: 0.7,
})

test('curves reach the gain where they should', () => {
  expect(bandDb(band('bell'), 1000)).toBeCloseTo(6, 3)
  expect(bandDb(band('bell'), 20)).toBeCloseTo(0, 1)
  expect(bandDb(band('low_shelf'), 20)).toBeCloseTo(6, 1)
  expect(bandDb(band('low_shelf'), 18_000)).toBeCloseTo(0, 1)
  expect(bandDb(band('low_shelf'), 1000)).toBeCloseTo(3, 1)
  expect(bandDb(band('high_shelf', -9), 18_000)).toBeCloseTo(-9, 0)
  expect(bandDb(band('high_shelf'), 20)).toBeCloseTo(0, 1)
  // No shelf has a bump, however high its Q is.
  expect(bandDb({ ...band('low_shelf'), q: 8 }, 700)).toBeLessThan(6)
  expect(bandDb(band('notch'), 1000)).toBeLessThan(-60)
  expect(bandDb({ ...band('bell'), enabled: false }, 1000)).toBe(0)
})

import { expect, test } from 'vitest'
import { compareBeats } from './beatStats'

test('no transitions and a real zero percent are different', () => {
  const stats = compareBeats({ smart: { energy: 1 } })
  expect(stats.smart.percent).toBe(0)
  expect(stats.smart.total).toBe(1)
  expect(stats.conservative.percent).toBeNull()
  expect(stats.difference).toBeNull()
})

test('compare rates in percentage points even with unequal totals and shared tempo', () => {
  const stats = compareBeats({
    conservative: { aligned: 1, grid: 3 },
    smart: { aligned: 3, shared_tempo: 2, energy: 3 },
    dj: { aligned: 100 },
  })
  expect(stats.smart.matched).toBe(5)
  expect(stats.smart.percent).toBe(62.5)
  expect(stats.difference).toBe(37.5)
  expect(stats.dj.total).toBe(100)
  expect(compareBeats({ conservative: { aligned: 1 }, smart: { energy: 1 } }).difference).toBe(-100)
})

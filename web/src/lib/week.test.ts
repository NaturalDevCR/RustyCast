import { expect, test } from 'vitest'
import { lanes, parts } from './week'

test('windows past midnight continue on the next day', () => {
  expect(parts({ from: '22:00', to: '02:00', days: [7] })).toEqual([
    { day: 6, from: 1320, to: 1440 },
    { day: 0, from: 0, to: 120 },
  ])
  expect(parts({ from: '08:00', to: '08:00', days: [1] })).toEqual([
    { day: 0, from: 480, to: 1440 },
    { day: 1, from: 0, to: 480 },
  ])
  expect(parts({ from: '00:00', to: '00:00' })).toHaveLength(7)
})

test('overlapping blocks share the width', () => {
  const block = (from: number, to: number, day = 0) => ({ day, from, to })
  const placed = lanes([
    block(0, 100),
    block(50, 150),
    block(120, 200),
    block(200, 300),
    block(0, 9, 1),
  ])
  expect(placed.map((b) => [b.lane, b.lanes])).toEqual([
    [0, 2],
    [1, 2],
    [0, 2],
    [0, 1],
    [0, 1],
  ])
})

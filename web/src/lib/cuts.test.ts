import { expect, test } from 'vitest'
import { heights, join, move, readTime, split, swap, writeTime, type Part } from './cuts'

const part = (start: number, title: string, selected = true): Part => ({
  start,
  title,
  artist: 'Band',
  selected,
})
const parts = [part(0, 'A'), part(60, 'B', false), part(100, 'C')]
const starts = (all: Part[]) => all.map((p) => p.start)

test('times are read as they are written', () => {
  for (const [seconds, text] of [
    [0, '0:00'],
    [63.25, '1:03.3'],
    [59.96, '1:00'],
    [9.5, '0:09.5'],
    [3723, '1:02:03'],
    [36000.1, '10:00:00.1'],
  ] as const) {
    expect(writeTime(seconds)).toBe(text)
    expect(readTime(text)).toBeCloseTo(Math.round(seconds * 10) / 10)
  }
  expect([readTime('90'), readTime(' 1:05,5 '), readTime('75:00')]).toEqual([90, 65.5, 4500])
  for (const bad of ['', 'x', '1:75', '1:60:00', '-1', '1:2:3:4']) expect(readTime(bad)).toBeNull()
})

test('cuts keep a distance from each other', () => {
  expect(starts(move(parts, 1, 70.04, 200))).toEqual([0, 70, 100])
  expect(starts(move(parts, 1, 0, 200))).toEqual([0, 5, 100])
  expect(starts(move(parts, 1, 500, 200))).toEqual([0, 95, 100])
  expect(starts(move(parts, 2, 500, 200))).toEqual([0, 60, 195])
  // The first part always begins at the beginning.
  expect(move(parts, 0, 10, 200)).toBe(parts)
  expect(move(parts, 1, NaN, 200)).toBe(parts)
})

test('parts are split and joined', () => {
  expect(starts(split(parts, 0, 20, 200))).toEqual([0, 20, 60, 100])
  // Near its end, and outside of it.
  expect(starts(split(parts, 0, 59, 200))).toEqual([0, 55, 60, 100])
  expect(starts(split(parts, 2, 20, 200))).toEqual([0, 60, 100, 150])
  expect(split([part(0, 'A')], 0, 4, 9)).toHaveLength(1)
  const joined = join(parts, 0)
  expect(joined.map((p) => [p.title, p.selected])).toEqual([
    ['A', true],
    ['C', true],
  ])
  expect(join(parts, 2)).toBe(parts)
})

test('names can be the other way around', () => {
  expect(swap(parts)[0]).toMatchObject({ title: 'Band', artist: 'A', start: 0 })
})

test('silence is flat and songs are high', () => {
  const shown = heights(new Uint8Array([0, 80, 170, 255]))
  expect([shown[0], shown[1], shown[3]]).toEqual([0, 0, 255])
  expect(shown[2]).toBeGreaterThan(200)
})

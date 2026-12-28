import { expect, test } from 'vitest'
import { between, free, leaf, limit, movable, parent, trail, tree, within } from './tree'

test('paths', () => {
  expect([parent('a/b/c'), parent('a'), leaf('a/b'), leaf('a')]).toEqual(['a/b', '', 'b', 'a'])
  expect(trail('a/b')).toEqual(['', 'a', 'a/b'])
  expect(trail('')).toEqual([''])
  expect([within('a', 'a/b'), within('a', 'ab'), within('', 'x')]).toEqual([true, false, true])
})

test('the tree has all folders, sorted, with totals and inherited limits', () => {
  const found = tree([
    { path: '', tracks: 1, seconds: 10 },
    { path: 'Mix 10', tracks: 2, seconds: 20, stations: [1, 2] },
    { path: 'Mix 2/Deep/Down', tracks: 3, seconds: 30 },
    { path: 'Mix 10/In', tracks: 4, seconds: 40, stations: [2, 3] },
  ])
  const root = found.get('')!
  expect(root.total).toBe(10)
  expect([root.seconds, found.get('Mix 10')!.seconds]).toEqual([100, 60])
  expect(root.inside.map((b) => b.path)).toEqual(['Mix 2', 'Mix 10'])
  expect(found.get('Mix 2')!.total).toBe(3)
  expect(limit(found, 'Mix 10/In')).toEqual([2])
  expect(limit(found, 'Mix 10/Unknown')).toEqual([1, 2])
  expect(limit(found, 'Mix 2')).toBeNull()
})

test('folders cannot move into themselves', () => {
  expect(movable(['a/b'], '')).toBe(true)
  expect(movable(['a/b'], 'a')).toBe(false)
  expect(movable(['a'], 'a/b/c')).toBe(false)
  expect(movable(['a'], 'ab')).toBe(true)
})

test('names and ranges', () => {
  expect(free('New', ['new', 'New 2'])).toBe('New 3')
  expect(between([1, 2, 3, 4], 4, 2)).toEqual([2, 3, 4])
  expect(between([1, 2], 9, 2)).toEqual([2])
})

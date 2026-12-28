import { expect, test } from 'vitest'
import { COLORS, colorsOf } from './colors'

const items = (n: number, color = '') =>
  Array.from({ length: n }, (_, i) => ({ id: i + 1, settings: { color } }))

test('no two lists get the same color', () => {
  const [lists, wheels] = colorsOf(items(40), items(10))
  const all = [...lists!.values(), ...wheels!.values()]
  expect(new Set(all).size).toBe(50)
  for (const color of all) expect(color).toMatch(/^#[0-9a-f]{6}$/)
})

test('colors chosen by hand stay, and the others avoid them', () => {
  const lists = items(12)
  // What the first one would have got.
  lists[7]!.settings.color = COLORS[1]!
  const [colors] = colorsOf(lists)
  expect(colors!.get(8)).toBe(COLORS[1])
  expect([...colors!].filter(([, c]) => c === COLORS[1])).toHaveLength(1)
  // A new list changes nothing for those before.
  const [more] = colorsOf([...lists, { id: 13, settings: { color: '' } }])
  for (const [id, color] of colors!) expect(more!.get(id)).toBe(color)
})

test('names can be read on any color', () => {
  const [black] = colorsOf(items(1, '#000000'))
  const [white] = colorsOf(items(1, '#ffffff'))
  expect(black!.get(1)).not.toBe('#000000')
  expect(white!.get(1)).not.toBe('#ffffff')
})

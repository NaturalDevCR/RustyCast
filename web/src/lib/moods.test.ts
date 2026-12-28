import { expect, test } from 'vitest'
import { EXAMPLES, NO_LIMITS, automatic } from './moods'
import { texts } from './texts'

test('a mood without energy, tempo and genres is only given by hand', () => {
  expect(automatic(NO_LIMITS)).toBe(false)
  expect(automatic({ ...NO_LIMITS, not_genres: ['Metal'] })).toBe(false)
  expect(automatic({ ...NO_LIMITS, tempo_max: 90 })).toBe(true)
  expect(automatic({ ...NO_LIMITS, genres: ['Salsa'] })).toBe(true)
})

test('the examples have names without commas and cover all energies', () => {
  for (const example of EXAMPLES)
    for (const name of texts[example.name]) expect(name).toMatch(/^[^,]{1,40}$/)
  for (let energy = 1; energy <= 10; energy++)
    expect(
      EXAMPLES.some((e) => e.limits.energy_min! <= energy && energy <= e.limits.energy_max!),
    ).toBe(true)
})

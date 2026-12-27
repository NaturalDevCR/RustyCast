import { expect, test } from 'vitest'
import { KEYS, keyName } from './keys'

test('every key has a name', () => {
  expect(KEYS).toHaveLength(24)
  expect(KEYS.slice(0, 3)).toEqual(['1A', '1B', '2A'])
  const names = (language: 'en' | 'es') =>
    ['8A', '8B', '3A', '12B'].map((code) => keyName(code, language))
  expect(names('en')).toEqual(['A minor', 'C major', 'B♭ minor', 'E major'])
  expect(names('es')).toEqual(['La menor', 'Do mayor', 'Si♭ menor', 'Mi mayor'])
  expect(new Set(KEYS.map((code) => keyName(code, 'es'))).size).toBe(24)
})

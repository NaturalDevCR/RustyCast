import { expect, test } from 'vitest'
import { KINDS, blank, complete, type Rule } from './rules'

test('a new rule waits for its values', () => {
  for (const type of KINDS) expect(blank(type).type).toBe(type)
  const ready = KINDS.filter((type) => complete(blank(type)))
  expect(ready).toEqual(['added'])
})

test('a rule is complete with one value', () => {
  const yes: Rule[] = [
    { type: 'tempo', min: 120 },
    { type: 'energy', min: 7 },
    { type: 'year', max: 1999 },
    { type: 'key', keys: ['8A'] },
    { type: 'folder', values: [''] },
    { type: 'mood', values: [1] },
    { type: 'added', from: '2026-01-01' },
  ]
  expect(yes.filter((r) => !complete(r))).toEqual([])
  expect(complete({ type: 'tempo', min: null, max: null })).toBe(false)
  expect(complete({ type: 'added', days: null, from: null, to: null })).toBe(false)
})

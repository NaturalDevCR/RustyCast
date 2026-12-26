import { readdirSync, readFileSync } from 'node:fs'
import { expect, test } from 'vitest'
import { texts } from './texts'

const root = new URL('..', import.meta.url).pathname
const sources = readdirSync(root, { recursive: true, encoding: 'utf8' })
  .filter((f) => /\.(svelte|ts)$/.test(f) && !/texts(\.test)?\.ts$|schema/.test(f))
  .map((f) => readFileSync(root + f, 'utf8'))
  .join('\n')

test('translations use the same placeholders', () => {
  for (const [key, [en, es]] of Object.entries(texts)) {
    const names = (s: string) => (s.match(/\{\w+\}/g) ?? []).sort()
    expect(names(es), key).toEqual(names(en))
  }
})

test('every text is used', () => {
  // Those put together from values of the API, for example `alert.${kind}`.
  const prefixes = [...sources.matchAll(/`([a-z_.]+\.)\$\{/g)].map((m) => m[1]!)
  const unused = Object.keys(texts).filter(
    (key) => !sources.includes(`'${key}'`) && !prefixes.some((p) => key.startsWith(p)),
  )
  expect(unused).toEqual([])
})

import { readdirSync, readFileSync } from 'node:fs'
import { expect, test } from 'vitest'
import { messages, spanish } from './messages'
import { texts } from './texts'

const crates = new URL('../../../crates/', import.meta.url).pathname
const read = (folder: string) =>
  readdirSync(crates + folder, { recursive: true, encoding: 'utf8' })
    // What only appears in the terminal stays in English.
    .filter((f) => f.endsWith('.rs') && !/(^|\/)(main|config)\.rs$/.test(f))
    .map((f) => readFileSync(`${crates}${folder}/${f}`, 'utf8'))
    .join('\n')

const server = read('rustycast-server/src')
const split = readFileSync(`${crates}rustycast-downloads/src/split.rs`, 'utf8')
const all = [
  server,
  split,
  ...['dsp', 'media', 'scheduler', 'store'].map((c) => read(`rustycast-${c}/src`)),
]
const rust = all.join('\n')
const template = (s: string) => s.replace(/\{[^}]*\}/g, '{}')
const find = (pattern: RegExp, text: string) => [...text.matchAll(pattern)]

test('the explanations of the server are translated', () => {
  const found = [
    ...find(/\b(?:invalid|conflict|bad)\(\s*(?:format!\(\s*)?"([^"]+)"/g, rust),
    ...find(/\bErr\(\s*(?:format!\(\s*)?"([^"]+)"/g, rust),
    ...find(/map_err\(\|_\| format!\(\s*"([^"]+)"/g, rust),
    ...find(
      /#\[error\("([^"]+)"\)\]/g,
      split + read('rustycast-media/src') + read('rustycast-dsp/src'),
    ),
  ].map((m) => template(m[1]!))
  // Those with a code of their own have a text for it.
  const coded = find(
    /(?:ApiError::new|Self::new|refuse)\(\s*(?:StatusCode::\w+,\s*)?"(\w+)",\s*(?:format!\(\s*)?"([^"]+)"/g,
    server,
  )
    .filter((m) => !(`error.${m[1]}` in texts))
    .map((m) => template(m[2]!))
  expect(found.length).toBeGreaterThan(60)
  expect(coded.length).toBeGreaterThan(0)
  const missing = [...new Set([...found, ...coded])].filter((m) => !(m in messages))
  expect(missing).toEqual([])
})

test('every translated explanation exists in the server', () => {
  const migration = readFileSync(
    new URL('../../../deploy/linux/transfer.py', import.meta.url),
    'utf8',
  )
  const known = new Set(find(/"([^"\n]+)"/g, rust + migration).map((m) => template(m[1]!)))
  expect(Object.keys(messages).filter((m) => !known.has(m))).toEqual([])
})

test('every problem of the download module has a text', () => {
  const source = readFileSync(`${crates}rustycast-downloads/src/lib.rs`, 'utf8')
  const codes = find(/Self::\w+(?:\(_\))? => "(\w+)",/g, source).map((m) => m[1]!)
  expect(codes.length).toBeGreaterThan(10)
  const named = Object.keys(texts).filter((key) => key.startsWith('module.problem.'))
  // And one for those of a newer server.
  const expected = [...codes, 'unknown'].map((code) => `module.problem.${code}`)
  expect(named.sort()).toEqual(expected.sort())
})

test('every failure of a download has a text', () => {
  const source = readFileSync(`${crates}rustycast-server/src/downloads/preview.rs`, 'utf8')
  const codes = [
    ...find(/\(StatusCode::\w+, "(\w+)"\)/g, source),
    ...find(/LinkError::\w+ => "(\w+)"/g, source),
  ].map((m) => `error.${m[1]}`)
  expect(codes.length).toBeGreaterThan(15)
  expect(codes.filter((code) => !(code in texts))).toEqual([])
})

test('every action in the log has a name', () => {
  const actions = [
    ...find(/\baudit\([^"]*?"([a-z_.]+)"/g, server),
    ...find(/\baudit\(a, if [^"]*"[^"]+" \} else \{ "([a-z_.]+)"/g, server),
    ...find(/\bchange(?:_playlist)?\([^"]*?"([a-z_.]+)"/g, server),
    ...find(/\bbegin\([^"]*?"([a-z_.]+)"/g, server),
  ].map((m) => m[1]!)
  expect(new Set(actions).size).toBeGreaterThan(30)
  expect([...new Set(actions)].filter((a) => !(`action.${a}` in texts))).toEqual([])
})

test('the parts that change are kept', () => {
  expect(spanish('`Rock` cannot be used as a name')).toBe('«Rock» no se puede usar como nombre')
  expect(spanish('eq.bands[0].q must be between 0.1 and 18')).toBe(
    'eq.bands[0].q debe estar entre 0.1 y 18',
  )
  expect(spanish('something new')).toBeUndefined()
  for (const [en, es] of Object.entries(messages)) {
    expect(es.split('{}').length, en).toBe(en.split('{}').length)
  }
})

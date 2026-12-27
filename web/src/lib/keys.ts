import type { Code } from './i18n.svelte'

/** Notes of the minor (A) and major (B) keys, from number 1 to 12. */
const NOTES = [
  ['A♭', 'B'],
  ['E♭', 'F♯'],
  ['B♭', 'D♭'],
  ['F', 'A♭'],
  ['C', 'E♭'],
  ['G', 'B♭'],
  ['D', 'F'],
  ['A', 'C'],
  ['E', 'G'],
  ['B', 'D'],
  ['F♯', 'A'],
  ['D♭', 'E'],
]
const SPANISH: Record<string, string> = {
  A: 'La',
  B: 'Si',
  C: 'Do',
  D: 'Re',
  E: 'Mi',
  F: 'Fa',
  G: 'Sol',
}

/** All codes, in the order of the wheel. */
export const KEYS = NOTES.flatMap((_, i) => [`${i + 1}A`, `${i + 1}B`])

/** `8A` is A minor. */
export function keyName(code: string, language: Code): string {
  const major = code.endsWith('B')
  const note = NOTES[parseInt(code) - 1]?.[major ? 1 : 0]
  if (!note) return code
  return language === 'es'
    ? `${SPANISH[note[0]!]}${note.slice(1)} ${major ? 'mayor' : 'menor'}`
    : `${note} ${major ? 'major' : 'minor'}`
}

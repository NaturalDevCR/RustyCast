import type { S } from './api'

export type Rule = S['TrackRule']
export type Kind = Rule['type']

export const KINDS = [
  'tempo',
  'energy',
  'key',
  'genre',
  'mood',
  'artist',
  'year',
  'folder',
  'added',
] as const

/** A rule as it begins, before somebody fills it in. */
export function blank(type: Kind): Rule {
  switch (type) {
    case 'tempo':
    case 'energy':
    case 'year':
      return { type, min: null, max: null }
    case 'key':
      return { type, keys: [], compatible: true }
    case 'genre':
    case 'artist':
    case 'folder':
    case 'mood':
      return { type, values: [], not: false }
    case 'added':
      return { type, days: 30 }
  }
}

/** Whether the server can be asked about it. */
export function complete(rule: Rule): boolean {
  switch (rule.type) {
    case 'tempo':
    case 'energy':
    case 'year':
      return rule.min != null || rule.max != null
    case 'key':
      return rule.keys.length > 0
    case 'added':
      return rule.days != null || !!rule.from || !!rule.to
    default:
      return rule.values.length > 0
  }
}

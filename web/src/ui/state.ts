import type { S } from '../lib/api'
import { has, t } from '../lib/i18n.svelte'

export function stateText(s: S['StationStatus']): string {
  if (!s.enabled) return t('state.stopped')
  if (s.paused) return t('state.paused')
  if (s.closed) return t('state.closed')
  const key = `state.${s.state}`
  return has(key) ? t(key) : s.state
}

export function sourceText(source: S['Source'], playlist: string): string {
  if (source.type === 'queue') return t('source.queue')
  if (source.type === 'request') return t('source.request')
  return playlist || '–'
}

/** Colors for playlists. Blocks always carry a name too, so color never stands alone. */
export const COLORS = [
  '#3b82f6',
  '#f97316',
  '#14b8a6',
  '#a855f7',
  '#ec4899',
  '#22c55e',
  '#eab308',
  '#ef4444',
]

export function colorOf(item: { id: number; settings: { color?: string } }): string {
  return item.settings.color || COLORS[item.id % COLORS.length]!
}

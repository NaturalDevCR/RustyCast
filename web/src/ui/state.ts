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

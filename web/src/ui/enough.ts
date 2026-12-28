import type { S } from '../lib/api'
import { span } from '../lib/format'
import { t } from '../lib/i18n.svelte'
import { busiest } from '../lib/week'
import { ask } from './ask.svelte'

type Hours = S['Window'][]

/**
 * The time that a playlist would play on its busiest day, if that is more than it has songs for.
 * Announcements repeat on purpose, and an empty playlist says so elsewhere.
 */
export function excess(p: S['Playlist'], hours: Hours, kind = p.settings.kind.type) {
  const spot = ['every_songs', 'every_minutes', 'hourly'].includes(kind)
  const minutes = busiest(hours)
  return !spot && p.tracks && minutes > Math.ceil(p.seconds / 60) ? minutes * 60 : null
}

/** Asks before a playlist gets more hours than it has music for. */
export async function enough(
  p: S['Playlist'],
  hours: Hours,
  kind = p.settings.kind.type,
): Promise<boolean> {
  const time = excess(p, hours, kind)
  // Who only moves hours, or makes them shorter, has answered already.
  if (!time || busiest(hours) <= busiest(p.settings.windows ?? [])) return true
  return ask(
    t('schedule.too_long_ask', { name: p.name, time: span(p.seconds), hours: span(time) }),
    t('schedule.too_long_ok'),
  )
}

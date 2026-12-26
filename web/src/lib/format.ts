import { lang } from './i18n.svelte'

/** 3:07 or 1:02:03 */
export function clock(seconds: number | null | undefined): string {
  if (seconds == null || !isFinite(seconds)) return '–'
  const s = Math.max(0, Math.round(seconds))
  const two = (n: number) => String(n).padStart(2, '0')
  const h = Math.floor(s / 3600)
  const m = Math.floor(s / 60) % 60
  return h ? `${h}:${two(m)}:${two(s % 60)}` : `${m}:${two(s % 60)}`
}

/** 4 h 12 min */
export function span(seconds: number): string {
  const minutes = Math.round(seconds / 60)
  const days = Math.floor(minutes / 1440)
  if (days >= 3) return `${days} d ${Math.floor((minutes % 1440) / 60)} h`
  const h = Math.floor(minutes / 60)
  return h ? `${h} h ${minutes % 60} min` : `${minutes} min`
}

export function bytes(n: number | null | undefined): string {
  if (n == null) return '–'
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let i = 0
  while (n >= 1000 && i < units.length - 1) {
    n /= 1000
    i++
  }
  return `${n.toLocaleString(lang.code, { maximumFractionDigits: n < 10 && i > 1 ? 1 : 0 })} ${units[i]}`
}

export function time(seconds: number, timeZone?: string): string {
  return new Date(seconds * 1000).toLocaleTimeString(lang.code, {
    hour: '2-digit',
    minute: '2-digit',
    // The same in both languages, and like the hours of the schedule.
    hourCycle: 'h23',
    timeZone: timeZone || undefined,
  })
}

export function dateTime(seconds: number | null | undefined, timeZone?: string): string {
  if (!seconds) return '–'
  return new Date(seconds * 1000).toLocaleString(lang.code, {
    dateStyle: 'medium',
    timeStyle: 'short',
    hourCycle: 'h23',
    timeZone: timeZone || undefined,
  })
}

/** "Artist – Title", or only the title. */
export function song(t: { artist?: string | null; title: string }): string {
  return t.artist ? `${t.artist} – ${t.title}` : t.title
}

const FLAGS = 0x1f1e6 - 65
export function country(code: string | null | undefined): string {
  if (!code) return ''
  const flag = String.fromCodePoint(...[...code].map((c) => c.charCodeAt(0) + FLAGS))
  return `${flag} ${countryName(code)}`
}

export function countryName(code: string): string {
  try {
    return new Intl.DisplayNames([lang.code], { type: 'region' }).of(code) ?? code
  } catch {
    return code
  }
}

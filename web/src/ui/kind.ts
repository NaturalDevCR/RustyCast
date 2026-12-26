import type { S } from '../lib/api'
import { lang, t } from '../lib/i18n.svelte'

export function kindText(k: S['PlaylistKind']): string {
  switch (k.type) {
    case 'rotation':
      return `${t('kind.rotation')} · ${k.weight}`
    case 'every_songs':
      return t('kind.every_songs.text', { n: k.songs })
    case 'every_minutes':
      return t('kind.every_minutes.text', { n: k.minutes })
    case 'hourly':
      return t('kind.hourly.text', { n: String(k.minute).padStart(2, '0') })
    default:
      return t(`kind.${k.type}`)
  }
}

/** Short names of days, Monday first. */
export function dayNames(weekday: 'short' | 'narrow' = 'short'): string[] {
  // 1 January 2024 was a Monday.
  return Array.from({ length: 7 }, (_, d) =>
    new Date(2024, 0, d + 1).toLocaleDateString(lang.code, { weekday }),
  )
}

/** For example "06:30–10:30 lun–vie". */
export function hours(windows: S['Window'][] | undefined): string {
  if (!windows?.length) return t('schedule.always')
  const names = dayNames()
  return windows
    .map((w) => {
      const days = [...(w.days ?? [])].sort()
      const row = days.length > 2 && days.at(-1)! - days[0]! === days.length - 1
      const text =
        !days.length || days.length === 7
          ? ''
          : row
            ? ` ${names[days[0]! - 1]}–${names[days.at(-1)! - 1]}`
            : ` ${days.map((d) => names[d - 1]).join(', ')}`
      return `${w.from.slice(0, 5)}–${w.to.slice(0, 5)}${text}`
    })
    .join(' · ')
}

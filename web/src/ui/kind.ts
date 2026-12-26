import type { S } from '../lib/api'
import { t } from '../lib/i18n.svelte'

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

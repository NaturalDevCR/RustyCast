import type { S } from './api'
import type { Theme } from './theme.svelte'

export type Block = S['PageBlock']
export type Design = Required<S['PageDesign']>

/** All parts, in the order in which they first appear. */
export const BLOCKS: Block[] = [
  'header',
  'cover',
  'track',
  'progress',
  'player',
  'requests',
  'recent',
  'text',
  'links',
  'apps',
]
/** Those about the current song, which stay together. */
export const NOW: Block[] = ['cover', 'track', 'progress', 'player']

/** How bright a color looks, from 0 to 1. */
export function luminance(hex: string): number {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const c = parseInt(hex.slice(i, i + 2), 16) / 255
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4
  }) as [number, number, number]
  return 0.2126 * r + 0.7152 * g + 0.0722 * b
}

/** Black or white, whichever is easier to read on a color. */
export const readable = (hex: string) => (luminance(hex) > 0.179 ? '#000000' : '#ffffff')

/** Light or dark texts: as chosen, or what can be read on the background. */
export function pageTheme({ theme, background: b }: Design): Theme {
  if (theme !== 'auto') return theme
  if (b.type === 'color') return luminance(b.color) > 0.179 ? 'light' : 'dark'
  if (b.type === 'gradient')
    return (luminance(b.from) + luminance(b.to)) / 2 > 0.179 ? 'light' : 'dark'
  return 'auto'
}

/** Consecutive parts about the current song form one group. */
export function groups(blocks: Block[]): Block[][] {
  const result: Block[][] = []
  for (const block of blocks) {
    const last = result.at(-1)
    if (last && NOW.includes(block) && NOW.includes(last[0]!)) last.push(block)
    else result.push([block])
  }
  return result
}

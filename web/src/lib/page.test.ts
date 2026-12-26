import { expect, test } from 'vitest'
import { groups, luminance, pageTheme, readable, type Design } from './page'

test('texts stay readable on any color', () => {
  for (const color of ['#000000', '#ffffff', '#ff0000', '#777777', '#ffe000', '#1e90ff']) {
    const [a, b] = [luminance(color), luminance(readable(color))]
    expect((Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05), color).toBeGreaterThan(4.5)
  }
})

test('the background decides between light and dark', () => {
  const design = (theme: Design['theme'], background: Design['background']) =>
    pageTheme({ theme, background } as Design)
  expect(design('auto', { type: 'color', color: '#fafafa' })).toBe('light')
  expect(design('auto', { type: 'gradient', from: '#000000', to: '#203040', angle: 0 })).toBe(
    'dark',
  )
  expect(design('light', { type: 'color', color: '#000000' })).toBe('light')
  expect(design('auto', { type: 'music' })).toBe('auto')
})

test('parts about the song stay together', () => {
  expect(groups(['header', 'cover', 'track', 'recent', 'player'])).toEqual([
    ['header'],
    ['cover', 'track'],
    ['recent'],
    ['player'],
  ])
})

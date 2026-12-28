import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { toasts } from './toast.svelte'

// It looks for the language of the browser.
vi.mock('./i18n.svelte', () => ({ t: (key: string) => key, errorText: String }))

beforeEach(() => void vi.useFakeTimers())
afterEach(() => {
  vi.runAllTimers()
  vi.useRealTimers()
})
const shown = () => toasts.list.map((x) => [x.text, x.times])

test('the same message is counted instead of repeated', () => {
  toasts.show('Saved')
  toasts.show('Saved')
  toasts.show('Not saved', true)
  toasts.show('Saved')
  expect(shown()).toEqual([
    ['Saved', 3],
    ['Not saved', 1],
  ])
})

test('a repeated message stays as long as a new one', () => {
  toasts.show('Saved')
  vi.advanceTimersByTime(3000)
  toasts.show('Saved')
  vi.advanceTimersByTime(3000)
  expect(shown()).toEqual([['Saved', 2]])
  vi.advanceTimersByTime(600)
  expect(shown()).toEqual([])
  toasts.show('Saved')
  expect(shown()).toEqual([['Saved', 1]])
})

test('a closed message begins to count again', () => {
  toasts.show('Saved')
  toasts.close(toasts.list[0]!.id)
  vi.advanceTimersByTime(3000)
  toasts.show('Saved')
  // The time of the closed one must not end this one.
  vi.advanceTimersByTime(1000)
  expect(shown()).toEqual([['Saved', 1]])
})

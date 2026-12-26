import { expect, test } from 'vitest'
import { addDays, covered, DAY, resolve, spans, WEEK, weekday } from './week'

const MONDAY = '2026-12-21'
const at = (day: number, hour: number) => day * DAY + hour * 60

test('windows past midnight continue on the next day', () => {
  expect(weekday(MONDAY)).toBe(0)
  expect(addDays('2026-12-31', 1)).toBe('2027-01-01')
  // On Sunday night, seen from the week before and after.
  expect(spans([{ from: '22:00', to: '02:00', days: [7] }], MONDAY)).toEqual([
    { from: 0, to: at(0, 2), since: -120 },
    { from: at(6, 22), to: WEEK, since: at(6, 22) },
  ])
  expect(spans([{ from: '08:00', to: '08:00', days: [1] }], MONDAY)).toEqual([
    { from: at(0, 8), to: at(1, 8), since: at(0, 8) },
  ])
  expect(spans([], MONDAY)).toEqual([{ from: 0, to: WEEK, since: -Infinity }])
})

test('seasons count from the day on which a window opens', () => {
  const night = { from: '22:00', to: '02:00', first_date: '2026-12-24', last_date: '2026-12-24' }
  expect(spans([night], MONDAY)).toEqual([{ from: at(3, 22), to: at(4, 2), since: at(3, 22) }])
  expect(spans([night], addDays(MONDAY, 7))).toEqual([])
})

test('overlapping programs are resolved like on the server', () => {
  const program = (key: string, from: string, to: string, priority = 0) => ({
    key,
    priority,
    spans: spans([{ from, to, days: [1] }], MONDAY),
  })
  const programs = [
    program('long', '08:00', '20:00'),
    program('late', '10:00', '12:00'),
    program('strong', '11:00', '13:00', 5),
  ]
  const rotation = [
    { key: 'a', priority: 9, spans: spans([], MONDAY) },
    program('b', '06:00', '09:00'),
  ]
  const slots = resolve(
    programs,
    rotation,
    spans([{ from: '02:00', to: '05:00', days: [1] }], MONDAY),
  )
  expect(slots.map((s) => [s.from / 60, s.closed ? 'closed' : s.keys.join('+')])).toEqual([
    [0, 'a'],
    [2, 'closed'],
    [5, 'a'],
    [6, 'a+b'],
    [8, 'long'],
    [10, 'late'],
    [11, 'strong'],
    [13, 'long'],
    [20, 'a'],
  ])
  expect(covered('late', programs[1]!.spans, slots)).toEqual([{ from: 660, to: 720 }])
})

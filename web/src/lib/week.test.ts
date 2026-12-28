import { expect, test } from 'vitest'
import {
  addDays,
  blocks,
  busiest,
  covered,
  depths,
  DAY,
  insert,
  lanes,
  moved,
  remove,
  resolve,
  spans,
  WEEK,
  weekday,
} from './week'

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

test('an opening can be moved alone or with the other days', () => {
  const work = [{ from: '08:00', to: '12:00', days: [1, 2, 3, 4, 5] }]
  const tuesday = blocks(work, MONDAY).find((b) => b.day === 1)!
  const later = { from: at(1, 10), to: at(1, 14) }
  const place = (to: { from: number; to: number }, all: boolean) =>
    insert(remove(work, tuesday, all), moved(work, tuesday, to, all))

  expect(place(later, true)).toEqual([{ from: '10:00', to: '14:00', days: [1, 2, 3, 4, 5] }])
  const alone = place(later, false)
  expect(alone).toEqual([
    { from: '08:00', to: '12:00', days: [1, 3, 4, 5] },
    { from: '10:00', to: '14:00', days: [2] },
  ])
  // Back at its place, it belongs to the others again.
  const back = blocks(alone, MONDAY).find((b) => b.window === 1)!
  const before = { from: at(1, 8), to: at(1, 12) }
  expect(insert(remove(alone, back, false), moved(alone, back, before, false))).toEqual(work)

  // To another day.
  expect(place({ from: at(2, 8), to: at(2, 12) }, true)[0]!.days).toEqual([2, 3, 4, 5, 6])
  expect(place({ from: at(5, 8), to: at(5, 12) }, false)).toEqual([
    { from: '08:00', to: '12:00', days: [1, 3, 4, 5, 6] },
  ])
})

test('every day is the same as all seven days', () => {
  const daily = [{ from: '22:00', to: '02:00', days: [] }]
  const [sunday, monday] = blocks(daily, MONDAY)
  expect([sunday!.day, sunday!.from, monday!.day]).toEqual([-1, -120, 0])
  const rest = remove(daily, sunday!, false)
  expect(rest[0]!.days).toEqual([1, 2, 3, 4, 5, 6])
  expect(insert(rest, { from: '22:00', to: '02:00', days: [7] })).toEqual(daily)
  const only = [{ from: '08:00', to: '08:00', days: [3] }]
  expect(remove(only, blocks(only, MONDAY)[0]!, false)).toEqual([])
})

test('things at the same time lie next to each other', () => {
  const item = (from: number, to: number) => ({ from, to })
  const list = [item(0, 10), item(2, 4), item(4, 6), item(5, 8), item(10, 12)]
  expect(lanes(list).map((x) => [x.item.from, x.lane, x.lanes])).toEqual([
    [0, 0, 3],
    [2, 1, 3],
    [4, 1, 3],
    [5, 2, 3],
    [10, 0, 1],
  ])
})

test('stronger programs lie on top and leave an edge of the others', () => {
  const item = (from: number, to: number) => ({ from, to })
  const programs = [item(0, 10), item(5, 20), item(8, 9), item(30, 40)]
  expect(depths(programs, [item(35, 50)])).toEqual([0, 1, 2, 1])
})

test('the busiest day of a playlist', () => {
  expect(busiest([])).toBe(0)
  expect(busiest([{ from: '08:00', to: '08:00' }])).toBe(DAY)
  const evening = { from: '22:00', to: '01:00', days: [2, 5] }
  expect(busiest([evening])).toBe(180)
  expect(busiest([evening, { from: '08:00', to: '09:30', days: [1, 5] }])).toBe(270)
  // Different seasons do not add up, but those that overlap do.
  const summer = { from: '10:00', to: '12:00', first_date: '2027-06-01', last_date: '2027-08-31' }
  const winter = { from: '10:00', to: '13:00', first_date: '2027-12-01', last_date: null }
  expect(busiest([summer, winter])).toBe(180)
  expect(busiest([summer, winter, evening])).toBe(360)
  expect(busiest([summer, { ...winter, first_date: '2027-08-31' }])).toBe(300)
})

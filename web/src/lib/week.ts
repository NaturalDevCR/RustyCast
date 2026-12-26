import type { S } from './api'

export type Part = { day: number; from: number; to: number }

const minutes = (time: string) => Number(time.slice(0, 2)) * 60 + Number(time.slice(3, 5))

/** Where a window appears in a week that begins on Monday. Days count from 0. */
export function parts(w: S['Window']): Part[] {
  const from = minutes(w.from)
  const to = minutes(w.to)
  const days = w.days?.length ? w.days : [1, 2, 3, 4, 5, 6, 7]
  return days.flatMap((d) => {
    const day = d - 1
    // The same time twice is a whole day. What goes past midnight continues on the next day.
    if (to > from) return [{ day, from, to }]
    const first = { day, from, to: 1440 }
    return to ? [first, { day: (day + 1) % 7, from: 0, to }] : [first]
  })
}

/** Puts blocks that overlap next to each other. */
export function lanes<T extends Part>(blocks: T[]): (T & { lane: number; lanes: number })[] {
  const sorted = [...blocks].sort((a, b) => a.day - b.day || a.from - b.from || b.to - a.to)
  const result: (T & { lane: number; lanes: number })[] = []
  let group: (T & { lane: number; lanes: number })[] = []
  let end = -1
  let day = -1
  for (const b of sorted) {
    if (b.day !== day || b.from >= end) {
      group = []
      end = -1
      day = b.day
    }
    let lane = 0
    while (group.some((g) => g.lane === lane && g.to > b.from)) lane++
    const placed = { ...b, lane, lanes: 1 }
    group.push(placed)
    result.push(placed)
    end = Math.max(end, b.to)
    const count = Math.max(...group.map((g) => g.lane)) + 1
    for (const g of group) g.lanes = count
  }
  return result
}

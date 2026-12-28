import type { S } from './api'

export const DAY = 1440
export const WEEK = 7 * DAY

/** Minutes since Monday 00:00. `since` is the real start, which can lie in the week before. */
export type Span = { from: number; to: number; since: number }

const minutes = (time: string) => Number(time.slice(0, 2)) * 60 + Number(time.slice(3, 5))

export function addDays(date: string, days: number): string {
  const d = new Date(`${date}T00:00:00Z`)
  d.setUTCDate(d.getUTCDate() + days)
  return d.toISOString().slice(0, 10)
}

/** 0 is Monday. */
export function weekday(date: string): number {
  return (new Date(`${date}T00:00:00Z`).getUTCDay() + 6) % 7
}

/** One opening of a window. It can begin in the week before and end in the next one. */
export type Block = { window: number; day: number; from: number; to: number }

/** In minutes. The same time twice is a whole day. */
const length = (w: S['Window']) => ((minutes(w.to) - minutes(w.from) + DAY - 1) % DAY) + 1

/**
 * How many minutes windows are open on the day on which they are open longest. Hours past midnight
 * count for the day on which they begin.
 */
export function busiest(windows: S['Window'][]): number {
  // Periods of dates that overlap do so when one of them begins.
  const dates = new Set(windows.map((w) => w.first_date ?? ''))
  const sums = [...dates].flatMap((date) => {
    const valid = windows.filter(
      (w) => (w.first_date ?? '') <= date && (!w.last_date || w.last_date >= date),
    )
    return [1, 2, 3, 4, 5, 6, 7].map((day) =>
      valid.reduce(
        (sum, w) => (w.days?.length && !w.days.includes(day) ? sum : sum + length(w)),
        0,
      ),
    )
  })
  return Math.max(0, ...sums)
}

export function blocks(windows: S['Window'][], monday: string): Block[] {
  return windows.flatMap((w, window) => {
    const begin = minutes(w.from)
    return [-1, 0, 1, 2, 3, 4, 5, 6].flatMap((day) => {
      if (w.days?.length && !w.days.includes(((day + 7) % 7) + 1)) return []
      const date = addDays(monday, day)
      if ((w.first_date && date < w.first_date) || (w.last_date && date > w.last_date)) return []
      const from = day * DAY + begin
      return from + length(w) > 0 ? [{ window, day, from, to: from + length(w) }] : []
    })
  })
}

/** When windows are open in the week that begins on `monday`. No windows at all means always. */
export function spans(windows: S['Window'][] | undefined, monday: string): Span[] {
  if (!windows?.length) return [{ from: 0, to: WEEK, since: -Infinity }]
  return blocks(windows, monday)
    .map((b) => ({ from: Math.max(0, b.from), to: Math.min(WEEK, b.to), since: b.from }))
    .sort((a, b) => a.from - b.from)
}

/** For example 08:30. */
export function clock(minute: number): string {
  const m = ((minute % DAY) + DAY) % DAY
  return `${String(Math.floor(m / 60)).padStart(2, '0')}:${String(m % 60).padStart(2, '0')}`
}

/** Unites windows with the same hours, so that they can be moved together again. */
function tidy(windows: S['Window'][]): S['Window'][] {
  const result: S['Window'][] = []
  for (const w of windows) {
    const same = result.find(
      (x) =>
        x.from.slice(0, 5) === w.from.slice(0, 5) &&
        x.to.slice(0, 5) === w.to.slice(0, 5) &&
        (x.first_date ?? null) === (w.first_date ?? null) &&
        (x.last_date ?? null) === (w.last_date ?? null),
    )
    if (!same) {
      result.push({ ...w })
      continue
    }
    const every = !same.days?.length || !w.days?.length
    const days = [...new Set([...(same.days ?? []), ...(w.days ?? [])])].sort()
    same.days = every || days.length === 7 ? [] : days
  }
  return result
}

export const insert = (windows: S['Window'][], ...more: S['Window'][]) =>
  tidy([...windows, ...more])

/** Takes away one opening, or its window with all days. */
export function remove(windows: S['Window'][], block: Block, all: boolean): S['Window'][] {
  return windows.flatMap((w, i) => {
    if (i !== block.window) return [w]
    const day = ((block.day + 7) % 7) + 1
    const days = (w.days?.length ? w.days : [1, 2, 3, 4, 5, 6, 7]).filter((d) => d !== day)
    return all || !days.length ? [] : [{ ...w, days }]
  })
}

/** The window of an opening after it was moved to other hours, and maybe to another day. */
export function moved(
  windows: S['Window'][],
  block: Block,
  { from, to }: { from: number; to: number },
  all: boolean,
): S['Window'] {
  const w = windows[block.window]!
  const day = Math.floor(from / DAY)
  const shift = (d: number) => ((((d - 1 + day - block.day) % 7) + 7) % 7) + 1
  return {
    ...w,
    from: clock(from),
    to: clock(to),
    days: all ? (w.days ?? []).map(shift).sort() : [((day + 7) % 7) + 1],
  }
}

/** Places things that happen at the same time next to each other. */
export function lanes<T extends { from: number; to: number }>(
  list: T[],
): { item: T; lane: number; lanes: number }[] {
  const result: { item: T; lane: number; lanes: number }[] = []
  let group: typeof result = []
  let ends: number[] = []
  const close = () => {
    for (const x of group) x.lanes = ends.length
    result.push(...group)
    group = []
    ends = []
  }
  for (const item of [...list].sort((a, b) => a.from - b.from || b.to - a.to)) {
    if (group.length && ends.every((e) => e <= item.from)) close()
    const free = ends.findIndex((e) => e <= item.from)
    const lane = free < 0 ? ends.length : free
    ends[lane] = item.to
    group.push({ item, lane, lanes: 0 })
  }
  close()
  return result
}

/**
 * How far each program is indented, in the order given. The list begins with the weakest, and
 * stronger ones lie on top without hiding the edge of the others.
 */
export function depths(list: { from: number; to: number }[], base: { from: number; to: number }[]) {
  const result: number[] = []
  for (const [i, x] of list.entries()) {
    const under = list.slice(0, i).flatMap((y, k) => (meet(x, y) ? [result[k]! + 1] : []))
    result.push(Math.max(base.some((y) => meet(x, y)) ? 1 : 0, ...under))
  }
  return result
}
const meet = (a: { from: number; to: number }, b: { from: number; to: number }) =>
  a.from < b.to && b.from < a.to

export type Program = { key: string; priority: number; spans: Span[] }
/** What can be heard. More than one key means that they alternate. */
export type Slot = { from: number; to: number; keys: string[]; closed: boolean }

/**
 * Who is heard when several want to play, by the rules of the server: the program with the highest
 * priority, among equals the one that started last, and without a program the whole rotation.
 */
export function resolve(programs: Program[], rotation: Program[], closed: Span[]): Slot[] {
  const all = [...programs, ...rotation].flatMap((p) => p.spans)
  const edges = [...new Set([0, WEEK, ...[...all, ...closed].flatMap((s) => [s.from, s.to])])]
  edges.sort((a, b) => a - b)
  const slots: Slot[] = []
  for (let i = 0; i + 1 < edges.length; i++) {
    const from = edges[i]!
    const to = edges[i + 1]!
    const since = (list: Span[]) =>
      list.reduce<number | null>(
        (best, s) => (s.from <= from && from < s.to ? Math.max(best ?? -Infinity, s.since) : best),
        null,
      )
    let keys: string[] = []
    const shut = since(closed) !== null
    if (!shut) {
      let best: { key: string; priority: number; since: number } | null = null
      for (const p of programs) {
        const start = since(p.spans)
        if (start === null) continue
        const wins =
          !best ||
          p.priority > best.priority ||
          (p.priority === best.priority && start >= best.since)
        if (wins) best = { key: p.key, priority: p.priority, since: start }
      }
      keys = best ? [best.key] : rotation.filter((p) => since(p.spans) !== null).map((p) => p.key)
    }
    const last = slots.at(-1)
    if (last && last.closed === shut && last.keys.join() === keys.join()) last.to = to
    else slots.push({ from, to, keys, closed: shut })
  }
  return slots
}

/** The parts of `list` in which something else is heard. */
export function covered(key: string, list: Span[], slots: Slot[]): { from: number; to: number }[] {
  return list.flatMap((s) =>
    slots
      .filter((x) => !x.keys.includes(key) && x.from < s.to && x.to > s.from)
      .map((x) => ({ from: Math.max(x.from, s.from), to: Math.min(x.to, s.to) })),
  )
}

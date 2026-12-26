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

/** When windows are open in the week that begins on `monday`. No windows at all means always. */
export function spans(windows: S['Window'][] | undefined, monday: string): Span[] {
  if (!windows?.length) return [{ from: 0, to: WEEK, since: -Infinity }]
  const result: Span[] = []
  for (const w of windows) {
    const begin = minutes(w.from)
    // The same time twice is a whole day.
    const length = ((minutes(w.to) - begin + DAY - 1) % DAY) + 1
    for (let day = -1; day < 7; day++) {
      if (w.days?.length && !w.days.includes(((day + 7) % 7) + 1)) continue
      const date = addDays(monday, day)
      if ((w.first_date && date < w.first_date) || (w.last_date && date > w.last_date)) continue
      const since = day * DAY + begin
      const from = Math.max(0, since)
      const to = Math.min(WEEK, since + length)
      if (from < to) result.push({ from, to, since })
    }
  }
  return result.sort((a, b) => a.from - b.from)
}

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

/** Shortest part in seconds. The same as in the server. */
export const SHORTEST = 5
/** Most parts of a recording. The same as in the server. */
export const MOST = 300

export type Part = {
  /** In seconds. A part ends where the next one begins. */
  start: number
  title: string
  artist: string
  selected: boolean
  known?: number | null
  track?: number | null
}

/** Where a part ends. */
export const end = (parts: Part[], i: number, duration: number) => parts[i + 1]?.start ?? duration

const tenths = (at: number) => Math.round(at * 10) / 10

/** `1:02:03.4`. The hours only if there are some. */
export function writeTime(seconds: number): string {
  const all = Math.max(0, Math.round(seconds * 10))
  const [h, m, s] = [Math.floor(all / 36000), Math.floor(all / 600) % 60, (all % 600) / 10]
  const two = (n: number) => String(n).padStart(2, '0')
  const rest = s.toFixed(all % 10 ? 1 : 0).padStart(all % 10 ? 4 : 2, '0')
  return h ? `${h}:${two(m)}:${rest}` : `${m}:${rest}`
}

/** Reads what `writeTime` writes, and also plain seconds. */
export function readTime(text: string): number | null {
  const match = /^(?:(?:(\d+):)?(\d+):)?(\d+(?:[.,]\d*)?)$/.exec(text.trim())
  if (!match) return null
  const [, h, m, s] = match
  const seconds = Number(s!.replace(',', '.'))
  if ((m && seconds >= 60) || (h && Number(m) >= 60)) return null
  return Number(h ?? 0) * 3600 + Number(m ?? 0) * 60 + seconds
}

/** Moves the beginning of a part, as far as its neighbors allow. */
export function move(parts: Part[], i: number, to: number, duration: number): Part[] {
  if (i < 1 || i >= parts.length || !isFinite(to)) return parts
  const low = parts[i - 1]!.start + SHORTEST
  const high = end(parts, i, duration) - SHORTEST
  const start = Math.min(high, Math.max(low, tenths(to)))
  return parts.map((p, k) => (k === i ? { ...p, start } : p))
}

/** Whether a part can become two. */
export const splittable = (parts: Part[], i: number, duration: number) =>
  parts.length < MOST && end(parts, i, duration) - parts[i]!.start >= 2 * SHORTEST

/** Makes two of a part, at a moment inside of it, or else in the middle. */
export function split(parts: Part[], i: number, at: number, duration: number): Part[] {
  const part = parts[i]
  if (!part || !splittable(parts, i, duration)) return parts
  const last = end(parts, i, duration)
  const inside = at > part.start && at < last
  const wanted = tenths(inside ? at : (part.start + last) / 2)
  const start = Math.min(last - SHORTEST, Math.max(part.start + SHORTEST, wanted))
  const second = { start, title: part.title, artist: part.artist, selected: part.selected }
  return [...parts.slice(0, i + 1), second, ...parts.slice(i + 1)]
}

/** Makes one of a part and the next one. */
export function join(parts: Part[], i: number): Part[] {
  const next = parts[i + 1]
  if (!next) return parts
  const selected = parts[i]!.selected || next.selected
  return parts.flatMap((p, k) => (k === i ? [{ ...p, selected }] : k === i + 1 ? [] : [p]))
}

/** For lists that name the title first. */
export const swap = (parts: Part[]): Part[] =>
  parts.map((p) => ({ ...p, title: p.artist, artist: p.title }))

/** The levels of the server as heights that show the difference between songs and silence. */
export function heights(levels: Uint8Array<ArrayBuffer>): Uint8Array<ArrayBuffer> {
  // From -60 to -5 LUFS.
  return levels.map((v) => Math.min(255, Math.max(0, ((v / 2 - 100 + 60) / 55) * 255)))
}

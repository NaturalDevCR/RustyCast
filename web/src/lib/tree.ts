import type { S } from './api'

/** Paths have `/` between folders. The main folder is the empty path. */
export const parent = (path: string) => path.slice(0, Math.max(0, path.lastIndexOf('/')))
export const leaf = (path: string) => path.slice(path.lastIndexOf('/') + 1)
export const join = (folder: string, name: string) => (folder ? `${folder}/${name}` : name)
export const within = (outer: string, inner: string) =>
  outer === '' || inner === outer || inner.startsWith(`${outer}/`)

/** A folder with all folders around it, from the outside to the inside. */
export function trail(path: string): string[] {
  const parts = path ? path.split('/') : []
  return ['', ...parts.map((_, i) => parts.slice(0, i + 1).join('/'))]
}

export type Branch = {
  path: string
  /** Tracks here and in all folders inside. */
  total: number
  /** How long they last together. */
  seconds: number
  stations: number[] | null
  inside: Branch[]
}

/** Turns the list of the server into a tree. Folders that are not in the list are added. */
export function tree(folders: S['Folder'][]): Map<string, Branch> {
  const found = new Map<string, Branch>()
  const branch = (path: string): Branch => {
    let b = found.get(path)
    if (!b) {
      b = { path, total: 0, seconds: 0, stations: null, inside: [] }
      found.set(path, b)
      if (path) branch(parent(path)).inside.push(b)
    }
    return b
  }
  branch('')
  for (const f of folders) {
    branch(f.path).stations = f.stations ?? null
    for (const path of trail(f.path)) {
      branch(path).total += f.tracks
      branch(path).seconds += f.seconds
    }
  }
  const order = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' })
  for (const b of found.values()) b.inside.sort((x, y) => order.compare(leaf(x.path), leaf(y.path)))
  return found
}

/** The stations that may use a folder because of its own limit or one around it. */
export function limit(found: Map<string, Branch>, path: string): number[] | null {
  let result: number[] | null = null
  for (const p of trail(path)) {
    const own = found.get(p)?.stations
    if (own) result = result ? result.filter((s) => own.includes(s)) : own
  }
  return result
}

/** Whether moving folders to another one makes sense. */
export const movable = (folders: string[], to: string) =>
  folders.every((f) => parent(f) !== to && !within(f, to))

/** `name`, or `name 2` and so on if it is in use. */
export function free(name: string, used: Iterable<string>): string {
  const taken = new Set([...used].map((x) => x.toLowerCase()))
  let result = name
  for (let n = 2; taken.has(result.toLowerCase()); n++) result = `${name} ${n}`
  return result
}

/** Everything between two entries of a list, including both. */
export function between<T>(list: T[], a: T, b: T): T[] {
  const [i, j] = [list.indexOf(a), list.indexOf(b)].sort((x, y) => x - y) as [number, number]
  return i < 0 ? [b] : list.slice(i, j + 1)
}

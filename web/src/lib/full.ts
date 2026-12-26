/** Settings from the server are always complete, only what we send may leave parts out. */
export type Full<T> = T extends (infer U)[]
  ? Full<U>[]
  : T extends object
    ? { [K in keyof T]-?: Full<T[K]> }
    : T

export const full = <T>(value: T) => value as Full<T>

/** A copy that can be edited. */
export const draft = <T>(value: T) => structuredClone(value) as Full<T>

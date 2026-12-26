import createClient from 'openapi-fetch'
import type { components, paths } from './schema'

export type S = components['schemas']

/** The header proves to the server that a request comes from this page. */
export const api = createClient<paths>({ baseUrl: '/', headers: { 'X-RustyCast': '1' } })

export class ApiError extends Error {
  constructor(
    public code: string,
    message: string,
    public status: number,
  ) {
    super(message)
  }
}

let onLoggedOut = () => {}
export function whenLoggedOut(f: () => void) {
  onLoggedOut = f
}

type Answer<T> = { data?: T; error?: unknown; response: Response }

/** Unwraps an answer, or throws what went wrong. */
export async function ok<T>(request: Promise<Answer<T>>): Promise<T> {
  let answer: Answer<T>
  try {
    answer = await request
  } catch {
    throw new ApiError('offline', 'the server does not answer', 0)
  }
  if (answer.response.ok) return answer.data as T
  const body = answer.error as Partial<S['ErrorBody']> | undefined
  if (answer.response.status === 401 && body?.code === 'unauthorized') onLoggedOut()
  throw new ApiError(
    body?.code ?? 'unknown',
    body?.message ?? answer.response.statusText,
    answer.response.status,
  )
}

/** For bodies that are not JSON. */
export async function send<T>(method: string, path: string, body?: BodyInit): Promise<T> {
  const request = fetch(path, { method, body, headers: { 'X-RustyCast': '1' } }).then(
    async (response) => {
      const value = await response.json().catch(() => undefined)
      return response.ok ? { data: value as T, response } : { error: value, response }
    },
  )
  return ok<T>(request)
}

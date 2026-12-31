import type { ApiError, S } from './api'

type Queue = Pick<S['DeepStatus'], 'ready' | 'running' | 'queued' | 'stage'>

/** Read faster while a job is running. A change of account or a write cancels the old read. */
export class DeepWatch<T extends Queue> {
  data = $state.raw<T>()
  error = $state.raw<ApiError>()
  #revision = $state(0)

  constructor(load: (signal: AbortSignal) => Promise<T> | null) {
    $effect(() => {
      void this.#revision
      const controller = new AbortController()
      const request = load(controller.signal)
      if (!request) return
      let timer: ReturnType<typeof setTimeout>
      request.then(
        (next) => {
          if (controller.signal.aborted) return
          this.data = next
          this.error = undefined
          const delay = next.stage || next.running != null ? 1000 : next.queued ? 3000 : 10000
          timer = setTimeout(() => this.refresh(), delay)
        },
        (error) => {
          if (controller.signal.aborted) return
          this.error = error
          timer = setTimeout(() => this.refresh(), 5000)
        },
      )
      return () => {
        controller.abort()
        clearTimeout(timer)
      }
    })
  }

  refresh() {
    this.#revision++
  }
}

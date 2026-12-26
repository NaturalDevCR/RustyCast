import { ApiError } from './api'
import { errorText, t } from './i18n.svelte'

type Toast = { id: number; text: string; bad: boolean }

class Toasts {
  list = $state<Toast[]>([])
  #next = 1

  show(text: string, bad = false) {
    const id = this.#next++
    this.list.push({ id, text, bad })
    setTimeout(() => this.close(id), bad ? 8000 : 3500)
  }

  close(id: number) {
    this.list = this.list.filter((t) => t.id !== id)
  }
}

export const toasts = new Toasts()

/** Runs something, reports problems, and tells whether it worked. */
export async function attempt(work: () => Promise<unknown>, done?: string): Promise<boolean> {
  try {
    await work()
    if (done) toasts.show(done)
    return true
  } catch (e) {
    if (!(e instanceof ApiError)) console.error(e)
    toasts.show(e instanceof ApiError ? errorText(e) : t('error.unknown'), true)
    return false
  }
}

import { api, ApiError, ok, send, type S } from './api'
import { errorText, t } from './i18n.svelte'

const PIECE = 8 * 1024 * 1024
const AUDIO =
  /\.(mp3|m4a|m4b|mp4|aac|flac|ogg|oga|opus|wav|aif|aiff|aifc|caf|wma|ape|wv|mka|webm|ac3|mpc|tta)$/i

export type Item = {
  id: number
  file: File
  folder: string
  sent: number
  state: 'waiting' | 'sending' | 'done' | 'failed'
  error: string
}

class Uploads {
  items = $state<Item[]>([])
  #next = 1
  #running = 0

  add(files: Iterable<{ file: File; path: string }>, folder: string) {
    for (const { file, path } of files) {
      if (!AUDIO.test(file.name)) continue
      const inner = path.split('/').slice(0, -1).join('/')
      this.items.push({
        id: this.#next++,
        file,
        folder: [folder, inner].filter(Boolean).join('/'),
        sent: 0,
        state: 'waiting',
        error: '',
      })
    }
    this.#work()
  }

  retry(item: Item) {
    item.state = 'waiting'
    this.#work()
  }

  clear() {
    this.items = this.items.filter((i) => i.state === 'waiting' || i.state === 'sending')
  }

  get busy() {
    return this.items.some((i) => i.state === 'waiting' || i.state === 'sending')
  }

  #work() {
    while (this.#running < 2) {
      const item = this.items.find((i) => i.state === 'waiting')
      if (!item) return
      item.state = 'sending'
      this.#running++
      this.#send(item)
        .then(
          () => (item.state = 'done'),
          (e) => {
            item.state = 'failed'
            item.error = e instanceof ApiError ? errorText(e) : t('error.unknown')
          },
        )
        .finally(() => {
          this.#running--
          this.#work()
        })
    }
  }

  async #send(item: Item) {
    const { file, folder } = item
    const body = { folder, name: file.name, size: file.size }
    let state = await ok(api.POST('/api/v1/uploads', { body }))
    let failures = 0
    while (state.track == null) {
      try {
        const piece = file.slice(state.offset, state.offset + PIECE)
        const path = `/api/v1/uploads/${state.id}?offset=${state.offset}`
        state = await send<S['UploadState']>('PATCH', path, piece)
        failures = 0
      } catch (e) {
        const temporary = e instanceof ApiError && (e.status === 0 || e.status >= 502)
        if (!temporary || ++failures > 6) throw e
        await new Promise((r) => setTimeout(r, 1000 * failures))
        // The server knows how much has arrived.
        const params = { path: { upload: state.id } }
        state = await ok(api.GET('/api/v1/uploads/{upload}', { params })).catch(() => state)
      }
      item.sent = state.offset
    }
    item.sent = file.size
  }
}

export const uploads = new Uploads()

addEventListener('beforeunload', (e) => {
  if (uploads.busy) e.preventDefault()
})

/** Files of a drop, including those in folders. */
export async function dropped(data: DataTransfer): Promise<{ file: File; path: string }[]> {
  const found: { file: File; path: string }[] = []
  // The list of entries is only valid until the first pause.
  const entries = [...data.items].map((i) => i.webkitGetAsEntry()).filter((e) => e !== null)
  async function walk(entry: FileSystemEntry, path: string) {
    if (entry.isFile) {
      const file = await new Promise<File>((yes, no) =>
        (entry as FileSystemFileEntry).file(yes, no),
      )
      found.push({ file, path: path + file.name })
      return
    }
    const reader = (entry as FileSystemDirectoryEntry).createReader()
    for (;;) {
      const part = await new Promise<FileSystemEntry[]>((yes, no) => reader.readEntries(yes, no))
      if (!part.length) break
      for (const e of part) await walk(e, `${path}${entry.name}/`)
    }
  }
  for (const e of entries) await walk(e, '')
  return found
}

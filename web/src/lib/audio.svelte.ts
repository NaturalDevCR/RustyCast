import type { S } from './api'
import { audition } from './transition'
import { toasts } from './toast.svelte'
import { t } from './i18n.svelte'

/** Listens to a station, or to a single track, inside the panel. */
class Monitor {
  preview = $state<string | null>(null)
  #endPreview?: () => void

  stopPreview() {
    this.#endPreview?.()
    this.#endPreview = undefined
    this.preview = null
  }

  togglePreview(key: string, song: S['UpcomingTrack']) {
    if (this.preview === key) return this.stopPreview()
    this.stop()
    this.preview = key
    const finish = (error: boolean) => {
      this.stopPreview()
      if (error) toasts.show(t('entry.failed'), true)
    }
    try {
      this.#endPreview = audition(song, finish)
    } catch {
      finish(true)
    }
  }

  station = $state<number | null>(null)
  track = $state<{ id: number; label: string } | null>(null)
  waiting = $state(false)
  /** Of a track, in seconds. No duration until the browser knows it. */
  position = $state(0)
  duration = $state(0)
  #audio = new Audio()

  /** The player at the bottom of the panel is there. */
  get open() {
    return this.station != null || this.track != null
  }

  constructor() {
    this.#audio.onplaying = () => (this.waiting = false)
    this.#audio.ontimeupdate = () => (this.position = this.#audio.currentTime)
    this.#audio.ondurationchange = () => {
      // That of a stream has no end.
      const { duration } = this.#audio
      this.duration = Number.isFinite(duration) ? duration : 0
    }
    this.#audio.onended = () => this.stop()
    this.#audio.onerror = () => {
      if (this.station || this.track) this.stop()
    }
  }

  #play(url: string) {
    this.stopPreview()
    this.position = this.duration = 0
    this.#audio.src = url
    this.waiting = true
    this.#audio.play().catch(() => this.stop())
  }

  toggleStation(s: S['StationStatus']) {
    if (this.station === s.id) return this.stop()
    this.track = null
    this.station = s.id
    const stream = s.streams.find((x) => x.format === 'mp3') ?? s.streams[0]
    // Same origin, even if a public address is configured.
    if (stream) this.#play(stream.url.replace(/^https?:\/\/[^/]+/, ''))
  }

  toggleTrack(id: number, label: string) {
    if (this.track?.id === id) return this.stop()
    this.station = null
    this.track = { id, label }
    this.#play(`/api/v1/tracks/${id}/audio`)
  }

  /** Goes on from another place of the track. */
  seek(to: number) {
    if (this.track) this.#audio.currentTime = this.position = to
  }

  stop() {
    this.stopPreview()
    this.station = null
    this.track = null
    this.waiting = false
    this.#audio.pause()
    // Otherwise the browser keeps loading a stream that never ends.
    this.#audio.removeAttribute('src')
    this.#audio.load()
  }
}

export const monitor = new Monitor()

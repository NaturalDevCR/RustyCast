import type { S } from './api'

/** Audition two short ranges locally. The server's schedule and play history never change.
 * Browser decoding and filters approximate the transition before station processing. */
export function audition(song: S['UpcomingTrack'], finish: (error: boolean) => void) {
  const mix = song.preview!
  const ctx = new AudioContext()
  const lead = Math.min(3, mix.from_time)
  const decks = [new Audio(), new Audio()] as const
  const controller = new AbortController()
  const { signal } = controller
  const fail = () => {
    if (!signal.aborted) finish(true)
  }
  const timeout = setTimeout(fail, 20000)
  let timer: ReturnType<typeof setTimeout> | undefined
  const master = ctx.createDynamicsCompressor()
  master.connect(ctx.destination)

  function prepare(audio: HTMLAudioElement, track: number, start: number, db: number) {
    const gain = ctx.createGain()
    const bass = ctx.createBiquadFilter()
    bass.type = 'lowshelf'
    bass.frequency.value = 140
    ctx.createMediaElementSource(audio).connect(bass).connect(gain).connect(master)
    const level = Math.min(2, 10 ** (db / 20)) * 0.65
    gain.gain.value = level
    const ready = new Promise<void>((resolve, reject) => {
      audio.addEventListener('error', () => reject(), { signal })
      audio.addEventListener(
        'loadedmetadata',
        () => {
          if (start >= audio.duration) {
            reject()
            return
          }
          if (start > 0) audio.currentTime = start
          if (!audio.seeking && audio.readyState >= 3) resolve()
          else audio.addEventListener('canplay', () => resolve(), { once: true, signal })
        },
        { once: true, signal },
      )
      audio.src = `/api/v1/tracks/${track}/audio`
      audio.preload = 'auto'
      audio.load()
    })
    return { gain: gain.gain, bass: bass.gain, level, ready }
  }
  const [old, next] = decks
  const a = prepare(old, mix.from_track, mix.from_time - lead, mix.from_gain)
  const b = prepare(next, song.track, song.cue_in, mix.to_gain)
  next.playbackRate = mix.speed
  next.onended = () => finish(false)
  function fade() {
    if (signal.aborted) return
    const left = mix.from_time - old.currentTime
    if (left > 0.015 && !old.ended) {
      timer = setTimeout(fade, Math.min(left * 900, 75))
      return
    }
    const at = ctx.currentTime
    for (const [deck, incoming] of [
      [a, false],
      [b, true],
    ] as const) {
      const curve = Float32Array.from(
        { length: 65 },
        (_, i) => Math.sin(((incoming ? i : 64 - i) * Math.PI) / 128) * deck.level,
      )
      deck.gain.setValueCurveAtTime(curve, at, mix.overlap)
      if (mix.bass_swap) {
        deck.bass.setValueAtTime(incoming ? -24 : 0, at)
        deck.bass.setValueAtTime(incoming ? -24 : 0, at + 0.4 * mix.overlap)
        deck.bass.linearRampToValueAtTime(incoming ? 0 : -24, at + 0.6 * mix.overlap)
      }
    }
    next.play().catch(fail)
    const duration = Math.min(mix.overlap + 4, song.seconds / mix.speed)
    timer = setTimeout(() => finish(false), duration * 1000)
  }
  Promise.all([ctx.resume(), a.ready, b.ready])
    .then(async () => {
      if (signal.aborted) return
      clearTimeout(timeout)
      await old.play()
      fade()
    })
    .catch(fail)
  return () => {
    controller.abort()
    clearTimeout(timeout)
    clearTimeout(timer)
    for (const audio of decks) {
      audio.onended = null
      audio.pause()
      audio.removeAttribute('src')
      audio.load()
    }
    void ctx.close()
  }
}

import type { S } from './api'
import type { t as translate } from './i18n.svelte'

type Translate = typeof translate

export function selectionText(reason: S['ChoiceReason'], fit: S['Selection'], t: Translate) {
  const parts: string[] = []
  // Keep order, timing, requests and other reasons alongside musical matches.
  if (!['energy_curve', 'harmony', 'tempo_energy'].includes(reason))
    parts.push(t(`dj.reason.${reason}`))
  if (fit.energy != null && fit.target != null)
    parts.push(t('dj.target', { energy: fit.energy.toFixed(1), goal: fit.target.toFixed(1) }))
  if (fit.tempo && fit.key) parts.push(t('dj.reason.harmony'))
  else if (fit.tempo && fit.energy_fit) parts.push(t('dj.reason.tempo_energy'))
  else if (fit.tempo) parts.push(t('dj.tempo_fit'))
  else if (fit.key) parts.push(t('dj.key_fit'))
  if (fit.energy_fit && (!fit.tempo || fit.key)) parts.push(t('dj.energy_fit'))
  return parts.length ? parts.join(' · ') : t(`dj.reason.${reason}`)
}

export function transitionText(mix: S['TransitionPreview'], matched: boolean, t: Translate) {
  const parts = [t(`dj.mix.${mix.kind}`)]
  const duration = (v: number) =>
    v < 0.1 ? Math.round(v * 1000) + ' ms' : Number(v.toFixed(2)) + ' s'
  if (mix.kind === 'blend') parts.push(duration(mix.fade_in))
  if (mix.kind === 'quick' || mix.kind === 'on_beat')
    parts.push(t('dj.outgoing', { time: duration(mix.fade_out) }))
  if (matched) parts.push(t('dj.synced'))
  if (matched && mix.outgoing_speed != null && mix.outgoing_speed !== 1)
    parts.push(t('beat_match.shared_tempo'))
  if (mix.bass_swap) parts.push(t('dj.swap'))
  return parts.join(' · ')
}

/** Match the sine/cosine amplitude ramps and the middle 20% bass exchange of the mixer. */
export function curves(mix: S['TransitionPreview'], incoming: boolean, level: number) {
  const gain = Float32Array.from(
    { length: 65 },
    (_, i) => Math.sin(((incoming ? i : 64 - i) * Math.PI) / 128) * level,
  )
  const bass = mix.bass_swap
    ? Float32Array.from({ length: 65 }, (_, i) => {
        const x = Math.min(1, Math.max(0, (i / 64) * 5 - 2))
        const smooth = x * x * (3 - 2 * x)
        return incoming ? smooth - 1 : -smooth
      })
    : null
  return { gain, bass, duration: incoming ? mix.fade_in : mix.fade_out }
}

/** Audition two short ranges locally. The server's schedule and play history never change.
 * Browser decoding and filters approximate the transition before station processing. */
export function audition(song: S['UpcomingTrack'], finish: (error: boolean) => void) {
  const mix = song.preview!
  const ctx = new AudioContext()
  const lead = Math.min(3, mix.from_time)
  // A single attenuation preserves the gain difference between decks.
  const scale = 0.65 / Math.max(1, 10 ** (Math.max(mix.from_gain, mix.to_gain) / 20))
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
    const source = ctx.createMediaElementSource(audio)
    source.connect(gain).connect(master)
    // Subtract the filtered low band, just like the two live decks.
    const bass = ctx.createGain()
    bass.gain.value = 0
    if (mix.bass_swap) {
      const pole = (1 - 0.01816) ** (48000 / ctx.sampleRate)
      source
        .connect(ctx.createIIRFilter([1 - pole], [1, -pole]))
        .connect(bass)
        .connect(gain)
    }
    const level = 10 ** (db / 20) * scale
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
  // The short preview starts in the last seconds of the outgoing ramp.
  old.playbackRate = mix.outgoing_speed ?? 1
  old.preservesPitch = next.preservesPitch = true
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
      const { gain, bass, duration } = curves(mix, incoming, deck.level)
      deck.gain.setValueCurveAtTime(gain, at, duration)
      if (bass) deck.bass.setValueCurveAtTime(bass, at, mix.fade_out)
    }
    next.play().catch(fail)
    const duration = Math.min(Math.max(mix.fade_in, mix.fade_out) + 4, song.seconds / mix.speed)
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

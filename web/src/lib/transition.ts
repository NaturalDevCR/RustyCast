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
  if (mix.kind === 'quick' || mix.kind === 'on_beat' || mix.stem_vocal)
    parts.push(t('dj.outgoing', { time: duration(mix.fade_out) }))
  if (matched) parts.push(t('dj.synced'))
  if (matched && mix.outgoing_speed != null && mix.outgoing_speed !== 1)
    parts.push(t('beat_match.shared_tempo'))
  if (mix.stem_vocal) parts.push(t('dj.stem_vocal'))
  if (mix.stem_bass) parts.push(t('dj.stem_bass'))
  else if (mix.bass_swap) parts.push(t('dj.swap'))
  if (mix.sound_change) parts.push(t('dj.sound_change'))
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

/** Forecasts are calculated again all the time. Less than this is no change: in seconds or dB, and
 * for speeds. */
const TOLERANCE = 0.05
const SPEED_TOLERANCE = 0.001

/** Whether a transition of the queue still sounds like it did before. */
export function sameTransition(a: S['UpcomingTrack'], b: S['UpcomingTrack']) {
  const facts = (u: S['UpcomingTrack']) => ({
    track: u.track,
    cue_in: u.cue_in,
    match: u.beat_match,
    ...u.preview,
  })
  const [x, y] = [facts(a), facts(b)] as Record<string, unknown>[]
  return [...new Set([...Object.keys(x), ...Object.keys(y)])].every((key) => {
    const [v, w] = [x[key], y[key]]
    return typeof v === 'number' && typeof w === 'number'
      ? Math.abs(v - w) < (key.endsWith('speed') ? SPEED_TOLERANCE : TOLERANCE)
      : v === w
  })
}

/** What has become of a transition that somebody listens to. `null` as long as it is still planned
 * like that, or already on air. Otherwise says where the song is now, if it still has one. */
export function changedTransition(
  song: S['UpcomingTrack'],
  upcoming: S['UpcomingTrack'][],
  on_air?: number,
) {
  if (upcoming.some((u) => u.preview && sameTransition(song, u))) return null
  const pair = (u: S['UpcomingTrack']) =>
    u.track === song.track && u.preview?.from_track === song.preview?.from_track
  let index = upcoming.findIndex(pair)
  if (index < 0 && on_air === song.track) return null
  if (index < 0) index = upcoming.findIndex((u) => u.track === song.track && u.preview)
  return { index }
}

/** What is heard: as processed for the broadcast, or the mix before that. */
export type Sound = 'air' | 'mix'

/** Frames of four samples from the server: left and right on air, then left and right of the same
 * moment before processing. Nothing is normalized here, because the difference in level is part of
 * the comparison. Only if one of the two exceeds full scale, which the browser would clip, both
 * are turned down by the same amount. */
export function previewClip(bytes: ArrayBuffer) {
  if (!bytes.byteLength || bytes.byteLength % 16 || bytes.byteLength > 30 * 48000 * 16)
    throw new Error('Invalid preview length')
  const view = new DataView(bytes)
  const frames = bytes.byteLength / 16
  const stereo = () => [new Float32Array(frames), new Float32Array(frames)]
  const sounds: Record<Sound, Float32Array<ArrayBuffer>[]> = { air: stereo(), mix: stereo() }
  const channels = [...sounds.air, ...sounds.mix]
  let peak = 1
  for (let i = 0; i < frames; i++) {
    for (let ch = 0; ch < 4; ch++) {
      const sample = view.getFloat32(16 * i + ch * 4, true)
      if (!Number.isFinite(sample)) throw new Error('Invalid preview sample')
      channels[ch][i] = sample
      peak = Math.max(peak, Math.abs(sample))
    }
  }
  return { sounds, frames, gain: 1 / peak }
}

/** The rate of the engine, so that the browser does not have to convert anything. */
function context() {
  try {
    return new AudioContext({ sampleRate: 48000 })
  } catch {
    return new AudioContext()
  }
}

/** Long enough that the change does not click. */
const SWITCH_SECS = 0.02
/** A little longer than the server tries. */
const PATIENCE_MS = 50000

export interface AuditionEvents {
  /** The rendered transition begins, with or without separated stems. */
  ready: (stems: boolean) => void
  /** The server could not render it, so the browser imitates it. */
  fallback: () => void
  finish: (error: boolean) => void
}

/** Plays a transition of the queue as the engine renders it. Both sounds run at the same time and
 * only one is heard, so changing between them keeps the position. */
export function audition(
  song: S['UpcomingTrack'],
  station: number,
  index: number,
  events: AuditionEvents,
) {
  const mix = song.preview!
  const ctx = context()
  const controller = new AbortController()
  const { signal } = controller
  let local: (() => void) | undefined
  let chosen: Sound = 'air'
  const players: AudioBufferSourceNode[] = []
  const volumes: Partial<Record<Sound, AudioParam>> = {}
  let level = 1
  let stopped = false
  let timeout = setTimeout(() => controller.abort(), PATIENCE_MS)
  async function render() {
    const [, response] = await Promise.all([
      ctx.resume(),
      fetch(`/api/v1/stations/${station}/queue/preview`, {
        method: 'POST',
        signal,
        headers: { 'Content-Type': 'application/json', 'X-RustyCast': '1' },
        body: JSON.stringify({ index, from_track: mix.from_track, track: song.track }),
      }),
    ])
    if (!response.ok) throw new Error('Preview unavailable')
    // Several megabytes may follow.
    clearTimeout(timeout)
    timeout = setTimeout(() => controller.abort(), PATIENCE_MS)
    const bytes = await response.arrayBuffer()
    if (stopped) return
    const { sounds, frames, gain } = previewClip(bytes)
    level = gain
    for (const sound of ['air', 'mix'] as const) {
      const audio = ctx.createBuffer(2, frames, 48000)
      sounds[sound].forEach((samples, ch) => audio.copyToChannel(samples, ch))
      const volume = ctx.createGain()
      volume.gain.value = sound === chosen ? level : 0
      volumes[sound] = volume.gain
      const player = ctx.createBufferSource()
      player.buffer = audio
      player.connect(volume).connect(ctx.destination)
      players.push(player)
    }
    players[0].onended = () => events.finish(false)
    const at = ctx.currentTime + 0.05
    players.forEach((player) => player.start(at))
    events.ready((response.headers.get('x-preview-stems') ?? 'none') !== 'none')
  }
  render()
    .catch(() => {
      if (stopped) return
      events.fallback()
      try {
        local = localPreview(ctx, song, events.finish)
      } catch {
        events.finish(true)
      }
    })
    .finally(() => clearTimeout(timeout))
  return {
    select(sound: Sound) {
      chosen = sound
      for (const [name, gain] of Object.entries(volumes)) {
        const now = ctx.currentTime
        gain.cancelScheduledValues(now)
        gain.setValueAtTime(gain.value, now)
        gain.linearRampToValueAtTime(name === sound ? level : 0, now + SWITCH_SECS)
      }
    },
    stop() {
      stopped = true
      clearTimeout(timeout)
      // The server notices, and stops rendering as well.
      controller.abort()
      for (const player of players) {
        player.onended = null
        player.disconnect()
      }
      if (local) local()
      else void ctx.close()
    },
  }
}

/** Without stems the original vocal needs the same short fade as the incoming deck. */
function localPreview(
  ctx: AudioContext,
  song: S['UpcomingTrack'],
  finish: (error: boolean) => void,
) {
  const plan = song.preview!
  const mix = plan.stem_vocal ? { ...plan, fade_out: plan.fade_in } : plan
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

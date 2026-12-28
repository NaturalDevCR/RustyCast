import { api, ok, type S } from './api'

export const NO_LIMITS: S['MoodLimits'] = {
  energy_min: null,
  energy_max: null,
  tempo_min: null,
  tempo_max: null,
  genres: [],
  not_genres: [],
}

/** Moods to begin with. The files of a library may name genres in English or in Spanish. */
export const EXAMPLES: {
  name: 'moods.calm' | 'moods.soft' | 'moods.lively' | 'moods.party'
  limits: Partial<S['MoodLimits']>
}[] = [
  {
    name: 'moods.calm',
    limits: {
      energy_min: 1,
      energy_max: 4,
      genres: ['Ambient', 'Ballad', 'Balada', 'Classical', 'Clásica', 'New Age'],
    },
  },
  {
    name: 'moods.soft',
    limits: {
      energy_min: 3,
      energy_max: 6,
      genres: ['Bossa Nova', 'Jazz', 'Soul', 'R&B', 'Soft Rock', 'Acoustic', 'Acústica'],
    },
  },
  {
    name: 'moods.lively',
    limits: { energy_min: 5, energy_max: 8, genres: ['Pop', 'Rock', 'Funk', 'Disco', 'Cumbia'] },
  },
  {
    name: 'moods.party',
    limits: {
      energy_min: 7,
      energy_max: 10,
      genres: ['Dance', 'House', 'Techno', 'Reggaeton', 'Salsa', 'Merengue'],
      not_genres: ['Ballad', 'Balada', 'Classical', 'Clásica'],
    },
  },
]

/** Whether songs get the mood on their own, and not only by hand. */
export const automatic = (l: S['MoodLimits']) =>
  [l.energy_min, l.energy_max, l.tempo_min, l.tempo_max].some((v) => v != null) ||
  !!l.genres?.length

export const loadMoods = (count = false) =>
  ok(api.GET('/api/v1/moods', { params: { query: { count } } }))

export const correct = (mood: number, tracks: number[], has: boolean | null) =>
  ok(api.PUT('/api/v1/moods/{mood}/tracks', { params: { path: { mood } }, body: { tracks, has } }))

export const suggestGenres = async (search: string) =>
  (
    await ok(api.GET('/api/v1/tracks/values', { params: { query: { field: 'genre', search } } }))
  ).map((v) => v.value)

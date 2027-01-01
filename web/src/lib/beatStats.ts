import type { S } from './api'

export function beatSummary(counts: Record<string, number> = {}) {
  const total = Object.values(counts).reduce((sum, n) => sum + n, 0)
  const matched = (counts.aligned ?? 0) + (counts.shared_tempo ?? 0)
  return { total, matched, percent: total ? (100 * matched) / total : null, counts }
}

export function compareBeats(stats: S['StationStatus']['beat_stats_by_mode']) {
  const conservative = beatSummary(stats.conservative)
  const smart = beatSummary(stats.smart)
  const dj = beatSummary(stats.dj)
  const difference =
    smart.percent == null || conservative.percent == null
      ? null
      : smart.percent - conservative.percent
  return { conservative, smart, dj, difference }
}

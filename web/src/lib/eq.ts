import type { S } from './api'

const RATE = 48_000

/** Frequency from 20 Hz to 20 kHz, on a logarithmic scale from 0 to 1. */
export const place = (hz: number) => Math.log(hz / 20) / Math.log(1000)

/** Frequency response of one band in dB. The same formulas as in the server (RBJ cookbook). */
export function bandResponse(b: Omit<S['EqBand'], 'dynamic'>): (hz: number) => number {
  if (!b.enabled || (b.kind !== 'notch' && b.gain_db === 0)) return () => 0
  const w0 = (2 * Math.PI * b.freq) / RATE
  const cos = Math.cos(w0)
  // A shelf is never steeper than this, as in the server.
  const shelf = b.kind === 'low_shelf' || b.kind === 'high_shelf'
  const alpha = Math.sin(w0) / (2 * (shelf ? Math.min(b.q, Math.SQRT1_2) : b.q))
  const a = Math.pow(10, b.gain_db / 40)
  let c: [number, number, number, number, number, number]
  switch (b.kind) {
    case 'bell':
      c = [1 + alpha * a, -2 * cos, 1 - alpha * a, 1 + alpha / a, -2 * cos, 1 - alpha / a]
      break
    case 'notch':
      c = [1, -2 * cos, 1, 1 + alpha, -2 * cos, 1 - alpha]
      break
    default: {
      const s = b.kind === 'low_shelf' ? 1 : -1
      const r = 2 * Math.sqrt(a) * alpha
      c = [
        a * (a + 1 - s * (a - 1) * cos + r),
        s * 2 * a * (a - 1 - s * (a + 1) * cos),
        a * (a + 1 - s * (a - 1) * cos - r),
        a + 1 + s * (a - 1) * cos + r,
        s * -2 * (a - 1 + s * (a + 1) * cos),
        a + 1 + s * (a - 1) * cos - r,
      ]
    }
  }
  return (hz: number) => {
    const w = (2 * Math.PI * hz) / RATE
    const power = (x: number, y: number, z: number) => {
      const re = x + y * Math.cos(w) + z * Math.cos(2 * w)
      const im = y * Math.sin(w) + z * Math.sin(2 * w)
      return re * re + im * im
    }
    return 10 * Math.log10(power(c[0], c[1], c[2]) / power(c[3], c[4], c[5]) + 1e-12)
  }
}

export function bandDb(b: Omit<S['EqBand'], 'dynamic'>, hz: number): number {
  return bandResponse(b)(hz)
}

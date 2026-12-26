import { tmpdir } from 'node:os'
import { join } from 'node:path'

export const data = join(tmpdir(), 'rustycast-e2e')

/** Some seconds of a chord as a WAV file. */
export function wav(hz: number, seconds: number): Buffer {
  const rate = 22_050
  const n = rate * seconds
  const file = Buffer.alloc(44 + n * 2)
  file.write('RIFF', 0)
  file.writeUInt32LE(36 + n * 2, 4)
  file.write('WAVEfmt ', 8)
  file.writeUInt32LE(16, 16)
  file.writeUInt16LE(1, 20)
  file.writeUInt16LE(1, 22)
  file.writeUInt32LE(rate, 24)
  file.writeUInt32LE(rate * 2, 28)
  file.writeUInt16LE(2, 32)
  file.writeUInt16LE(16, 34)
  file.write('data', 36)
  file.writeUInt32LE(n * 2, 40)
  for (let i = 0; i < n; i++) {
    const t = i / rate
    const beat = Math.exp(-4 * ((t * 2) % 1))
    const v = Math.sin(2 * Math.PI * hz * t) + Math.sin(2 * Math.PI * hz * (1 + hz / 2000) * t)
    file.writeInt16LE(Math.round(v * beat * 9000), 44 + i * 2)
  }
  return file
}

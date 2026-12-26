// Starts RustyCast with an empty data folder that disappears afterwards.
import { spawn } from 'node:child_process'
import { mkdirSync, rmSync } from 'node:fs'
import { data } from './data.ts'

rmSync(data, { recursive: true, force: true })
mkdirSync(data, { recursive: true })
const binary =
  process.env.RUSTYCAST_BIN ?? new URL('../../target/debug/rustycast', import.meta.url).pathname
const server = spawn(binary, {
  stdio: 'inherit',
  env: {
    ...process.env,
    RUSTYCAST_DATA_DIR: data,
    RUSTYCAST_LISTEN: '127.0.0.1:8765',
    RUSTYCAST_MDNS: 'false',
  },
})
server.on('exit', (code) => process.exit(code ?? 0))
for (const signal of ['SIGINT', 'SIGTERM'] as const) process.on(signal, () => server.kill(signal))

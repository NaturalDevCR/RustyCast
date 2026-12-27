// Starts RustyCast with an empty data folder that disappears afterwards, and releases of harmless
// scripts for its download module, so that nothing is fetched from GitHub or music sites.
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { mkdirSync, rmSync } from 'node:fs'
import { data } from './data.ts'

rmSync(data, { recursive: true, force: true })
mkdirSync(data, { recursive: true })
const root = new URL('../..', import.meta.url).pathname
const binary = process.env.RUSTYCAST_BIN ?? `${root}target/debug/rustycast`
const RELEASES = '127.0.0.1:8766'

// `cargo run` becomes the program that it runs, so ending this process ends the releases.
const releases = spawn(
  'cargo',
  [
    ...['run', '-q', '--locked', '-p', 'rustycast-downloads', '--features', 'fake'],
    ...['--example', 'fake-releases', '--', RELEASES],
  ],
  { stdio: ['ignore', 'pipe', 'inherit'], cwd: root },
)
const children = [releases]
const stop = (signal: NodeJS.Signals) => children.forEach((child) => child.kill(signal))
process.on('exit', () => stop('SIGTERM'))
for (const signal of ['SIGINT', 'SIGTERM'] as const) process.on(signal, () => stop(signal))
releases.on('exit', (code) => process.exit(code || 1))
// Its address, once it listens. It may have to be compiled first.
await once(releases.stdout, 'data')

const server = spawn(binary, {
  stdio: 'inherit',
  env: {
    ...process.env,
    RUSTYCAST_DATA_DIR: data,
    RUSTYCAST_LISTEN: '127.0.0.1:8765',
    RUSTYCAST_MDNS: 'false',
    RUSTYCAST_RELEASES_URL: `http://${RELEASES}`,
    RUSTYCAST_SITES_URL: `http://${RELEASES}`,
  },
})
children.push(server)
server.on('exit', (code) => process.exit(code ?? 0))

# Development

Needed: Rust (stable), CMake, a C compiler, Node 24 and [pnpm](https://pnpm.io). FFmpeg is needed for some tests, and Google Chrome for the end-to-end tests.

```bash
cd web && pnpm install && pnpm run build && cd ..
```

```bash
RUSTYCAST_DATA_DIR=./data cargo run -p rustycast-server
```

The interface becomes part of the executable, so build `web` first. For work on the interface, `pnpm run dev` in `web` shows changes at once and passes everything else on to port 8000, or to `RUSTYCAST_URL`.

## Parts

| | |
| --- | --- |
| `crates/rustycast-dsp` | Equalizer, dynamics, limiter, meters. No input or output |
| `crates/rustycast-media` | Decoders, tags, analysis, cue points, fingerprints |
| `crates/rustycast-scheduler` | Decides what plays next. Pure functions with a simulated clock in the tests |
| `crates/rustycast-engine` | One thread per station: mixes, applies the effects, encodes, distributes |
| `crates/rustycast-store` | SQLite database and its migrations |
| `crates/rustycast-server` | HTTP, access rules, users, webhooks, services in the background |
| `web` | Panel and player in Svelte 5 |
| `deploy` | Installers and examples for proxies |

The [design](superpowers/specs/2026-12-26-rustycast-v0.1-design.md) (in Spanish) explains the decisions.

## Checks

```bash
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

```bash
cd web && pnpm run lint && pnpm run check && pnpm run test && pnpm run e2e
```

After a change to the API, `pnpm run api` in `web` updates the description and the types. After a change to the dependencies, `deploy/notices.sh` updates the licenses.

Texts of the interface are in `web/src/lib/texts.ts`, in English and Spanish.

## Contributions

Contributions are under the MIT license. Do not copy code from AzuraCast: its license, the AGPL, does not allow that here.

## Release

1. Set the version in `Cargo.toml` and merge it.
2. Push a tag: `git tag v0.1.0 && git push origin v0.1.0`.

The workflow builds packages and Docker images for x86-64 and ARM64, tries the package, and publishes the release.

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
| `crates/rustycast-cues` | Musical sections, phrase boundaries, energy profiles and vocal intervals |
| `crates/rustycast-scheduler` | Decides what plays next. Pure functions with a simulated clock in the tests |
| `crates/rustycast-engine` | One thread per station: mixes, applies the effects, encodes, distributes |
| `crates/rustycast-downloads` | Finds, checks, installs and runs the tools of the [download module](downloads.md), reads links, downloads and converts songs, and keeps cookies. Knows nothing about HTTP or the database |
| `crates/rustycast-store` | SQLite database and its migrations |
| `crates/rustycast-server` | HTTP, access rules, users, webhooks, services in the background |
| `web` | Panel and player in Svelte 5 |
| `deploy` | Installers and examples for proxies |

The [design](superpowers/specs/2026-12-26-rustycast-v0.1-design.md) (in Spanish) explains the decisions. The download module has [its own](superpowers/specs/2026-12-26-downloader-module-design.md).

## Checks

```bash
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

```bash
cd web && pnpm run lint && pnpm run check && pnpm run test && pnpm run e2e
```

After a change to the API, `pnpm run api` in `web` updates the description and the types. After a change to the dependencies, `deploy/notices.sh` updates the licenses.

Texts of the interface are in `web/src/lib/texts.ts`, in English and Spanish.

### Comparing the local detectors

After [optional model setup](installation.md#optional-deep-analysis), use a controlled WAV of 30–600 seconds with clearly audible speech starting at 20 seconds and no earlier voice. The integration test uses a temporary library, prints both maps, checks timing and switches back and forth using the cache.

```bash
RUSTYCAST_DEEP_PYTHON=/opt/rustycast-deep/bin/python \
RUSTYCAST_TEST_DEEP_WAV=/absolute/path/to/control.wav \
cargo test -p rustycast-server --test server separate_and_compare_local_models -- --ignored --nocapture
```

## Download module

`RUSTYCAST_RELEASES_URL` replaces `https://api.github.com` as the place where the module looks for releases, and `RUSTYCAST_SITES_URL` the music sites that the server asks without yt-dlp. For work without the Internet there are fake ones. The tools are harmless scripts under their real names, and the songs are tones that last 3 seconds:

```bash
cargo run -p rustycast-downloads --features fake --example fake-releases
```

It prints its address. Start the server in another terminal:

```bash
RUSTYCAST_RELEASES_URL=http://127.0.0.1:8766 RUSTYCAST_SITES_URL=http://127.0.0.1:8766 RUSTYCAST_DATA_DIR=./data cargo run -p rustycast-server
```

Try `https://www.youtube.com/playlist?list=PLmixed`. `crates/rustycast-downloads/src/fake.rs` says which other addresses there are, and which fail in which way.

The end-to-end tests do the same. Tests must not ask GitHub or YouTube. On macOS, install FFmpeg first: the module has no build of it for that system.

`deploy/linux/check-tools.sh` downloads the real tools and runs them with the restrictions of the service. It needs root and systemd.

## Contributions

Contributions are under the MIT license. Do not copy code from AzuraCast: its license, the AGPL, does not allow that here. The same goes for [downtify](https://github.com/henriquesebastiao/downtify), which is under the AGPL-3.0: do not copy or translate its code for the download module.

## Release

1. Set the version in `Cargo.toml` and merge it.
2. Push a tag: `git tag v0.1.0 && git push origin v0.1.0`.

The workflow builds packages and Docker images for x86-64 and ARM64, tries the package, and publishes the release.

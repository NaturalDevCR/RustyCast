# RustyCast

Self-hosted, multi-station radio for private venues: hotels, bars, restaurants and similar. Written in Rust.

[Español](README.es.md)

> **Status: design stage.** There is no working software yet. The v0.1 design is under review.

## Planned for v0.1

- Multiple stations with AutoDJ, auto-cue and crossfade
- On-the-fly loudness normalization and a full DSP chain: EQ, AGC, multiband compressor, true-peak limiter
- Playlists, schedules, clockwheels, repeat prevention and guest requests by QR code
- MP3, Opus, FLAC and HLS streams, plus a PCM output for Snapcast
- Access rules by IP address and country
- Media library with duplicate detection
- Web interface in English and Spanish, REST API and webhooks
- Single binary for x86-64 and ARM64, Docker image and Proxmox installer (LXC or VM)

Read the [full v0.1 design](docs/superpowers/specs/2026-12-26-rustycast-v0.1-design.md) (in Spanish).

## License

[MIT](LICENSE). RustyCast is an independent project, not affiliated with AzuraCast.

# RustyCast

Radio multi-estación autoalojada para locales privados: hoteles, bares, restaurantes y similares. Escrita en Rust.

[English](README.md)

> **Estado: en diseño.** Todavía no hay software funcional. El diseño de v0.1 está en revisión.

## Previsto para v0.1

- Varias estaciones con AutoDJ, auto-cue y crossfade
- Normalización al vuelo y cadena DSP completa: EQ, AGC, compresor multibanda y limitador true-peak
- Playlists, horarios, clockwheels, anti-repetición y peticiones por código QR
- Transmisión en MP3, Opus, FLAC y HLS, más una salida PCM para Snapcast
- Reglas de acceso por IP y país
- Biblioteca con detección de duplicados
- Interfaz web en español e inglés, API REST y webhooks
- Un solo binario para x86-64 y ARM64, imagen Docker e instalador para Proxmox (LXC o VM)

Lee el [diseño completo de v0.1](docs/superpowers/specs/2026-12-26-rustycast-v0.1-design.md).

## Licencia

[MIT](LICENSE). RustyCast es un proyecto independiente, sin afiliación con AzuraCast.

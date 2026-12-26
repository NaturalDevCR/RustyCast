# RustyCast

Self-hosted radio with many stations for hotels, bars, restaurants and similar places. One small program written in Rust plays your music around the clock, mixes it, adjusts the sound, and sends it to any player on your network or on the Internet.

[Español](README.es.md)

![A station on air](docs/images/station.webp)

## What it does

- **Auto-DJ.** Finds the start, the end and the mixing point of every song and crossfades between them. Playlists by weight, by day and hour, every so many songs or minutes, or at a fixed minute of the hour. Clockwheels, closing hours, and rules against repeating songs and artists.
- **Sound.** Brings every song to the same loudness without touching the files, then a 10-band parametric equalizer, automatic gain, a 4-band compressor, stereo width and a true-peak limiter. Everything changes while you listen, and presets can follow the time of day.
- **Streams.** MP3, Opus, FLAC and HLS at fixed addresses, and raw audio for [Snapcast](docs/integrations.md#snapcast) and its synchronized rooms.
- **Requests.** Guests scan a QR code, search your music and ask for a song. You decide the limits, and whether somebody has to approve.
- **Library.** Upload in the browser or copy files into the folder. Plays MP3, FLAC, WAV, AIFF, ALAC, AAC, Ogg Vorbis and Opus, and more formats with FFmpeg. Edits tags and covers, and finds recordings that you have twice, even in different formats.
- **Access.** Block or allow addresses and whole countries, limit listeners, or accept only your own network. Works behind a [reverse proxy](docs/online.md).
- **Control.** Web panel in English and Spanish for computers and phones, four roles, history as CSV, webhooks, and a documented [REST API](docs/integrations.md#api) with live events.

| | |
| --- | --- |
| ![Schedule of a day](docs/images/schedule.webp) | ![Equalizer](docs/images/sound.webp) |
| ![Music library](docs/images/library.webp) | ![Overview of all stations](docs/images/overview.webp) |

In the schedule every playlist has a line of its own, however many coincide. The first line shows which one is heard.

## Install

### Proxmox VE

In the shell of the Proxmox server. It asks whether you want a container (LXC) or a virtual machine:

```bash
bash -c "$(curl -fsSL https://raw.githubusercontent.com/NaturalDevCR/RustyCast/main/deploy/proxmox/rustycast.sh)"
```

### Linux

Debian 12, Ubuntu 24.04 or newer, on x86-64 or 64-bit ARM such as a Raspberry Pi 4:

```bash
curl -fsSL https://raw.githubusercontent.com/NaturalDevCR/RustyCast/main/deploy/linux/install.sh | sudo sh
```

### Docker

```bash
docker run -d --name rustycast --network host --restart unless-stopped -v rustycast:/data -v ./music:/media/music ghcr.io/naturaldevcr/rustycast
```

There is also a [compose.yaml](compose.yaml). The image `latest-ffmpeg` plays rare formats too.

Then open `http://<address>:8000`. The first visit asks for a setup code, which the installers show and Docker prints in `docker logs rustycast`. More in [Installation](docs/installation.md): music folders, updates, backups and settings.

## Light

Measured on an Apple M4 Pro with 4 stations, all effects on and 60 listeners: 15 % of one processor core and 52 MB of memory. The Docker image is a download of about 41 MB. A Raspberry Pi 4 has not been measured yet.

## State of the project

This is the first version. Each part has automatic tests, and the installers were tried on Debian 12 and 13 and Ubuntu 24.04. The Proxmox installer was tried with simulated Proxmox commands and a real Debian virtual machine, but not yet on a real Proxmox server. A test of 24 hours without a break is still missing. Please [report](https://github.com/NaturalDevCR/RustyCast/issues) what does not work.

Planned: AAC streams and an integration for Home Assistant.

## More

[Installation](docs/installation.md) · [On the Internet](docs/online.md) · [Integrations and API](docs/integrations.md) · [Development](docs/development.md) · [Design](docs/superpowers/specs/2026-12-26-rustycast-v0.1-design.md) (in Spanish)

## License

[MIT](LICENSE). RustyCast contains [works of others](THIRD-PARTY.md) under their own licenses. It is an independent project and not affiliated with AzuraCast.

The license covers the software, not the music. Playing music in public usually needs a license from the collecting societies of your country.

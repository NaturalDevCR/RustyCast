# RustyCast

Self-hosted radio with as many stations as you need, for a private network or the Internet. One small program written in Rust plays your music around the clock, mixes it, adjusts the sound, and sends it to any player.

![A station on air](docs/images/station.webp)

## What it does

- **Auto-DJ.** Finds the start, the end and the mixing point of every song and crossfades between them. It can prefer songs with a [tempo, key and energy that fit](docs/library.md#songs-that-fit-together) and [match their beats](docs/library.md#matching-beats). Smart mode can gradually bring both songs to a shared tempo. **Up next** shows how often beats align and why some transitions skip alignment. Playlists by weight, by day and hour, every so many songs or minutes, or at a fixed minute of the hour. [Dynamic playlists](docs/library.md#dynamic-playlists) that fill themselves by tempo, energy, key, [mood](docs/library.md#moods), genre, artist, year, folder or age. Clockwheels, closing hours, and rules against repeating songs and artists.
- **Sound.** Choose [Hi-Fi](docs/sound.md) for transparent playback or enable loudness normalization, a 10-band parametric equalizer with [dynamic bands](docs/sound.md) and a live spectrum, automatic gain, a 4-band compressor, stereo width and a true-peak limiter. Everything changes while you listen, and presets can follow the time of day or belong to a playlist.
- **Tempo, key and energy.** Finds the BPM, the Camelot key and the [energy](docs/library.md#energy) of songs, reads the tempo and key that DJ software left in the tags, and [filters by both](docs/library.md#tempo-and-key).
- **Streams.** MP3, Opus, FLAC and HLS at fixed addresses, and raw audio for [Snapcast](docs/integrations.md#snapcast) and its synchronized rooms.
- **Requests.** Listeners scan a QR code, search your music and ask for a song. You decide the limits, and whether somebody has to approve. If you want, they can also ask for [songs that you do not have](docs/public-page.md#songs-that-are-missing) and say [which ones they like](docs/public-page.md#likes-and-dislikes).
- **Library.** Nested folders that you manage [like on your computer](docs/library.md), by dragging. Music for all stations or only for some, and playlists that stations share. Upload in the browser or copy files into the folder. Plays MP3, FLAC, WAV, AIFF, ALAC, AAC, Ogg Vorbis and Opus, and more formats with FFmpeg. Edits tags and covers, and finds recordings that you have twice, even in different formats.
- **Long recordings.** [Splits an album or a concert](docs/library.md#splitting-a-recording-into-songs) into named and numbered songs, by chapters, a list with times or silence. You see and correct the cuts first.
- **Public page.** A player for every station, with your own background, colors, logo, texts and order, or [your own CSS and JavaScript](docs/public-page.md).
- **Access.** Block or allow addresses and whole countries, limit listeners, or accept only your own network. Works behind a [reverse proxy](docs/online.md).
- **Control.** Web panel for computers and phones in English and Spanish, with a language selector, four roles, history as CSV, webhooks, and a documented [REST API](docs/integrations.md#api) with live events.
- **[Deep analysis](docs/installation.md#optional-deep-analysis).** Install optional CPU models from the panel to find vocals and song sections. Queue a folder or the whole library for analysis during quiet hours. Run up to four songs in parallel and filter the library by progress or completed results.
- **Download module.** Optional and [installed from the panel](docs/downloads.md). Downloads songs, albums and playlists from YouTube, YouTube Music and SoundCloud into the library with yt-dlp, in the format and quality of your choice. Finds those of Spotify and Deezer on YouTube, and can watch playlists for new songs.
- **Home Assistant.** An [integration](https://github.com/NaturalDevCR/ha-rustycast) with a media player for every station, moods, playlists, sensors and actions for automations.

| | |
| --- | --- |
| ![Schedule of a week](docs/images/schedule.webp) | ![Equalizer](docs/images/sound.webp) |
| ![Music library](docs/images/library.webp) | ![Overview of all stations](docs/images/overview.webp) |

In the schedule, every playlist has a color of its own, automatic or chosen by you. Drag blocks to other hours, days or playlists. Where several coincide, the one on top is heard.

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

This is the first version. Each part has automatic tests, and the installers were tried on Debian 12 and 13 and Ubuntu 24.04. On a real Proxmox server the container was installed successfully. The virtual machine was only tried with simulated Proxmox commands and a real Debian image. A test of 24 hours without a break is still missing. Please [report](https://github.com/NaturalDevCR/RustyCast/issues) what does not work.

Planned: AAC streams.

## More

[Installation](docs/installation.md) · [LXC to VM migration](docs/migration.md) · [Music library](docs/library.md) · [Sound](docs/sound.md) · [Public page](docs/public-page.md) · [On the Internet](docs/online.md) · [Download module](docs/downloads.md) · [Integrations and API](docs/integrations.md) · [Development](docs/development.md)

## License

[MIT](LICENSE). RustyCast contains [works of others](THIRD-PARTY.md) under their own licenses. It is an independent project and not affiliated with AzuraCast.

The license covers the software, not the music. Playing music in public usually needs a license from the collecting societies of your country.

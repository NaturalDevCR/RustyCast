# Installation

## Proxmox VE 8 and 9

```bash
bash -c "$(curl -fsSL https://raw.githubusercontent.com/NaturalDevCR/RustyCast/main/deploy/proxmox/rustycast.sh)"
```

- **Container (LXC), recommended:** Debian without privileges, 2 cores, 512 MB of memory, 16 GB of disk. Its console in Proxmox opens without a password. To ask for one, set it with `passwd` and delete `/etc/systemd/system/container-getty@.service.d/autologin.conf`.
- **Virtual machine:** Debian 13, 2 cores, 1 GB of memory, 16 GB of disk. It has no password. Set one with `qm guest passwd <ID> debian`, or give the installer a file with SSH keys.

Choose "Choose everything" to change these values, the storage, the VLAN or the address. The same values can be given as variables, without questions; the [beginning of the script](../deploy/proxmox/rustycast.sh) lists them.

To use a music folder of the Proxmox server in a container:

```bash
pct set <ID> -mp0 /tank/music,mp=/srv/music
```

Then set `media_dir` as described below. In a container without privileges, the files belong to "nobody" unless their owner on the server is shifted by 100000. Files that everybody can read will play, but tags and covers cannot be edited.

## Linux

```bash
curl -fsSL https://raw.githubusercontent.com/NaturalDevCR/RustyCast/main/deploy/linux/install.sh | sudo sh
```

This installs `/usr/local/bin/rustycast` and a service of systemd with a user of its own. All data is in `/var/lib/rustycast`. To see what the service says: `journalctl -u rustycast`.

To remove it, `sudo rustycast-update --uninstall`. Music, settings, backups and the [download module](downloads.md) with its cookies stay in `/var/lib/rustycast` until you delete that folder.

## Docker

Use [compose.yaml](../compose.yaml) or:

```bash
docker run -d --name rustycast --network host --restart unless-stopped -v rustycast:/data -v ./music:/media/music ghcr.io/naturaldevcr/rustycast
```

- Create the folder `music` first, readable and writable for user 1000. Otherwise use `--user` with the owner of the folder, and a data folder of the same owner.
- With `--network host`, RustyCast sees the real address of each listener. Rules by address and country need that. With `-p 8000:8000`, Docker may hide it.
- Tags: `latest`, a version like `0.1.0`, and `latest-ffmpeg` or `0.1.0-ffmpeg` with FFmpeg.

## Settings

Most settings are in the panel. These few are needed before it starts, in `config.toml` in the data folder or as environment variables, which come first:

| `config.toml` | Variable | Default |
| --- | --- | --- |
| `media_dir = "/srv/music"` | `RUSTYCAST_MEDIA_DIR` | `media` in the data folder |
| `listen = "0.0.0.0:8000"` | `RUSTYCAST_LISTEN` | port 8000 on all addresses |
| `analysis_threads = 2` | `RUSTYCAST_ANALYSIS_THREADS` | depends on the processor |
| `mdns = false` | `RUSTYCAST_MDNS` | `true`, announces the server on the network |
| | `RUSTYCAST_DATA_DIR` | `data`; the installers set it |
| | `RUSTYCAST_LOG` | `info` |

Afterwards, `sudo systemctl restart rustycast`.

The service cannot read `/home`. If your music is there, run `sudo systemctl edit rustycast` and add:

```ini
[Service]
ProtectHome=false
```

## Rare formats

RustyCast plays MP3, FLAC, WAV, AIFF, ALAC, AAC-LC, Ogg Vorbis and Opus by itself. For WMA, HE-AAC, Musepack and others, install FFmpeg, for example with `sudo apt install ffmpeg`, or use the Docker image with FFmpeg.

## Download module

An optional module downloads music with yt-dlp. An administrator installs it from the panel under Administration > Modules. It needs more memory and disk than the radio itself. See [Download module](downloads.md).

## Updates

| | |
| --- | --- |
| Linux | `sudo rustycast-update` |
| Proxmox container | `pct exec <ID> -- /usr/local/sbin/rustycast-update` |
| Docker | `docker compose pull && docker compose up -d` |

On Linux and in Proxmox the update checks the download and saves the database. If the new version does not start, the previous one and its database return. `rustycast-update v0.1.0` installs a certain version.

## Backups

RustyCast saves its database every day in the folder `backups`. The panel shows the backups under Administration > Backups, where you can also download them. They contain playlists, settings, users and history, but **not the music files**. Copy the music folder separately. The [download module](downloads.md#backups), its cookies and [recordings that wait to be split](downloads.md#splitting-long-recordings) are not in them either.

To restore one:

```bash
sudo systemctl stop rustycast
```

```bash
sudo runuser -u rustycast -- env RUSTYCAST_DATA_DIR=/var/lib/rustycast rustycast restore /var/lib/rustycast/backups/<file>
```

```bash
sudo systemctl start rustycast
```

## Locked out

Run these commands on the server like the one above, with the same `runuser … env …` in front:

- `rustycast reset-password <name>` prints a new password.
- `rustycast reset-access` removes the rules about who may open the panel. Restart the service afterwards.

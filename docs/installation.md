# Installation

## Proxmox VE 8 and 9

```bash
bash -c "$(curl -fsSL https://raw.githubusercontent.com/NaturalDevCR/RustyCast/main/deploy/proxmox/rustycast.sh)"
```

- **Container (LXC), recommended:** Debian without privileges, 2 cores, 512 MB of memory, 16 GB of disk. Its console in Proxmox opens without a password. To ask for one, set it with `passwd` and delete `/etc/systemd/system/container-getty@.service.d/autologin.conf`.
- **Virtual machine:** Debian 13, 2 cores, 1 GB of memory, 16 GB of disk. It has no password. Set one with `qm guest passwd <ID> debian`, or give the installer a file with SSH keys.

Choose "Choose everything" to change these values, the storage, the VLAN or the address. The [script](../deploy/proxmox/rustycast.sh) lists the variables for unattended installs.

For a new VM, **Choose everything → CPU type for the new VM → host** exposes the host CPU features to the guest. Use `RC_TYPE=vm RC_CPU=host` for unattended installation. Keep the default `x86-64-v2-AES` if you need to migrate between hosts with different CPU features. This choice leaves containers and existing VMs unchanged, including resumed installations.

For a VM, choose an active, writable storage that accepts **ISO images** for the temporary cloud-init CD. This can be different from the disk storage. Run `pvesm status -content iso` to see the choices or set `RC_ISO_STORAGE` to a listed storage ID. The installer ejects the CD before removing the temporary ISO.

If an earlier installer failed with `ide2: unable to associate path` before attaching a disk, inspect the unfinished VM with `qm config 122` (replace 122 with its ID). Only retry on the stopped, empty VM created by that installer. The command below keeps its CPU, memory and network adapter. Select the disk size, IP settings and any SSH keys again.

```bash
RC_RESUME_VM=122 bash -c "$(curl -fsSL https://raw.githubusercontent.com/NaturalDevCR/RustyCast/main/deploy/proxmox/rustycast.sh)"
```

The installer refuses to resume if the VM is running, has a disk (including an unused one), or lacks the `rustycast` tag. Leave existing disks intact and inspect the VM before taking further action.

To use a music folder of the Proxmox server in a container:

```bash
pct set <ID> -mp0 /tank/music,mp=/srv/music
```

Then set `media_dir` as described below. In a container without privileges, the files belong to "nobody" unless their owner on the server is shifted by 100000. Files that everybody can read will play, but tags and covers cannot be edited.

### Moving to a VM

On the destination open [Administration → Migration](migration.md#migrate-from-the-vm-panel) or use [rustycast-migrate](migration.md) to copy stations, settings, programs, library files and the rest of the installation. The destination needs its own Linux installation of RustyCast. A database backup alone leaves the music behind.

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
| | `RUSTYCAST_DEEP_PYTHON` | unset, use the [module in the panel](#optional-deep-analysis) |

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

RustyCast saves its database every day in the folder `backups`. The panel shows the backups under Administration > Backups, where you can also download them. They contain playlists, settings, users and history, but **not the music files**. Copy the music folder separately. The [download module](downloads.md#backups), its cookies, [recordings that wait to be split](downloads.md#splitting-long-recordings) and the Deep Analysis runtime are also separate. The database includes the analysis results and pending queue. For a complete copy use [rustycast-migrate](migration.md).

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

## Optional deep analysis

The standard detector is built in. The experimental detector uses [Demucs](https://github.com/adefossez/demucs) and [All-In-One](https://github.com/mir-aidj/all-in-one) on the server CPU. Review their terms and the model terms before use. The models and Python dependencies are separate from the RustyCast distribution.

### Install from the panel

On Linux x86-64 or ARM64 with glibc, including the Debian containers and VMs above, open **Administration → Modules → Deep analysis** as an administrator. Check the available memory and free disk space, then select **Install deep analysis**. The server needs an executable data directory and Internet access to GitHub and the model hosts. It downloads a [versioned runtime](deep-packaging.md) with its own CPU Python environment, FFmpeg and FFprobe, verifies the package and both model files, and tests a short synthetic recording. You can close the page while it runs. Music stays on the server. The base Docker image also works.

Allow at least 6 GiB of free disk space for installation and 3 GiB of **available** RAM for tests and jobs. Start with 4 GB or more of assigned memory, leaving room for the operating system and your stations. The default small LXC and VM need more RAM. For analysis, 1 GiB must remain available on the data disk before starting a track. When available memory drops below 384 MiB during processing the server stops the worker and waits five minutes before retrying a queued track. Memory detection includes visible cgroup limits.

In **Administration → Modules → Deep analysis**, start with **Parallel tracks → Automatic**. One worker gets each group of four CPU threads, with a minimum of one worker and a maximum of four. For example, eight threads allow two songs at four threads each. You can also select one to four workers. Each gets an equal whole number of threads within the saved budget. Before adding a second worker, the server checks for at least 6 GiB of available RAM and 2 GiB of free disk space. Each additional worker raises these thresholds by 3 GiB and 1 GiB respectively. Leave CPU and memory for live playback.

Pause the queue, wait for active songs to finish and select **Test models** for an offline benchmark. It measures one synthetic 31-second recording with the full thread budget and shows the time spent on vocal separation and section detection. It leaves the library untouched. To compare throughput with multiple workers, check the times in the queue log.

#### Choosing a separation model

Demucs is the default and works on CPU. For [Stem Fission Small](https://github.com/facebookresearch/stem-fission), pause the queue, wait for active jobs to finish and choose **Install Stem Fission Small**. Allow 6 GiB of free disk space and 6 GiB of available RAM for setup. The worker downloads about 1.8 GB of pinned code and weights, verifies SHA-256 digests and runs a short CPU check. Installation leaves the current selection unchanged. Choose **Separation model**, save and run **Test models** before resuming. Small processes one song at a time, including on CPU. Its CPU implementation splits spectral operations into smaller batches to limit peak memory. The benchmark can take several minutes. All-In-One still identifies sections on CPU.

To use either model in transitions, enable **Mix with separated vocals and bass**, save, then queue the songs in the library. New files follow the automatic analysis setting. See [mixing with stems](library.md#mixing-with-stems) for storage and playback details.

If you already have deep-v1, select **Update** to install deep-v2 with Demucs 4.1.0. The previous version continues working until you update. **Repair** reinstalls the runtime pinned to this server release. A new runtime becomes active only after it passes the test. Disable the module to suspend new analyses. Uninstalling removes the managed environment, models and pending work. Existing results and edits remain. Uninstalling resets the separator to Demucs. Delete cached stems separately to reclaim their disk space. Users with an external Python environment can still test and configure it in the panel. Remove the external override and restart the service to switch to managed installation.

### Manual setup for developers

To upgrade an external installation, create a fresh environment and change the interpreter path. From a matching source checkout, run the following as a user who can create a new environment at the chosen path. Use a machine with several GB of spare memory and disk, outside broadcast hours for the first test. The small default LXC configuration is unsuitable. You need uv, Git, FFmpeg, a C/C++ build toolchain, Python 3.11 development headers (for example, python3-dev on Debian 12 with the system interpreter) and Internet access during setup. The setup targets Linux with Python 3.11. A Debian 12 ARM64 container was used to test the CPU worker. The x86-64 setup defaults to the CPU wheel index for PyTorch. NATTEN compiles with one worker by default and may fail on newer Apple Clang toolchains.

```sh
sh deploy/setup-deep.sh /opt/rustycast-deep
```

For optional NVIDIA acceleration on Linux x86-64, use `RUSTYCAST_DEEP_CUDA=1 sh deploy/setup-deep.sh /opt/rustycast-deep` when creating the environment. This selects the [PyTorch CUDA 12.4 wheels](https://pytorch.org/get-started/previous-versions/). The guest needs a compatible driver and the service needs GPU device access. The default systemd unit isolates devices. The installer leaves those restrictions in place. After setting the external interpreter, enable **Use GPU when available** in the panel and run **Test models** to check which device actually ran the separation. GPU mode runs one song at a time. Section detection still runs on CPU. If CUDA is unavailable or separation fails on the GPU, the worker uses the CPU. Disable GPU mode to restore CPU parallelism.

The script prepares the weights inside the environment and checks their SHA-256 digests. Keep that directory readable and executable by the server. Keep FFmpeg on the service PATH. For systemd, add the following with `sudo systemctl edit rustycast` and restart the service when convenient.

```ini
[Service]
Environment=RUSTYCAST_DEEP_PYTHON=/opt/rustycast-deep/bin/python
```

Open a song and choose **Deep** under **Energy and sections**. Analysis uses local files and cached weights. The temporary audio tracks are discarded after the job. If setup is incomplete or the job fails or exceeds 30 minutes, the previous map remains available. Check the server log and run `/opt/rustycast-deep/bin/python -I crates/rustycast-server/src/library/deep.py --prepare` from the source checkout to verify the installation. Remove the environment setting and restart to disable new jobs. Cached maps remain usable.

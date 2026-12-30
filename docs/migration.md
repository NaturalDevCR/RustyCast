# Move RustyCast from an LXC to a VM

This procedure replaces the RustyCast data on a VM that already has the [Linux installation](installation.md#linux). It also works between two Linux servers. The manual example uses container **101**, a VM at **192.168.1.30** and the VM account **debian** with SSH and sudo access. Substitute your own values.

For a short interruption, use the [VM panel](#migrate-from-the-vm-panel). You can copy the library in advance while the LXC stays on air, then switch when you choose. The [manual command-line export](#export-on-the-proxmox-host) stops the source for the full transfer.

After a successful switch, keep the old LXC intact and powered off. Both installations share their server ID, accounts, credentials and scheduled jobs. You choose when to update the IP address, DNS records, domains and reverse proxy.

## What moves

- The complete SQLite database, including stations and their public pages, playlists, scheduling windows, clockwheels, DSP schedules, Auto DJ state, requests, queues, accounts, API keys, server settings, history and analysis results.
- The music library including unindexed files and empty folders. A configured external library such as a Proxmox bind mount is copied into the VM. RustyCast uses relative track paths, so the links between tracks and playlists stay intact.
- All other regular files under `/var/lib/rustycast`, including `config.toml`, modules, executable tools and cookies, pending recordings, artwork, cached files, backups and trash. The database snapshot includes committed WAL changes. Lock files and SQLite sidecars are excluded.
- The source service's `RUSTYCAST_MEDIA_DIR`, `RUSTYCAST_LISTEN`, `RUSTYCAST_ANALYSIS_THREADS` and `RUSTYCAST_MDNS` overrides are folded into the VM's configuration. If the tool rewrites `config.toml`, it keeps the original beside it. An external library becomes `media` or a new `media-import` folder if the old local library already occupies `media`.

The VM keeps its own RustyCast binary, Linux user, systemd unit, OS, IP, firewall, time zone, reverse proxy and certificates. Check both guests with `systemctl cat rustycast` and `timedatectl`. Match the time zone for stations that use the system clock. Recreate any other needed overrides, FFmpeg or external Python environments on the VM. Avoid copying systemd units or disk mounts wholesale.

## Prepare both guests

Use the same CPU architecture and a VM with the same or a newer RustyCast release. Both guests need Python 3.11 or newer with SQLite, available on Debian 12 and later with `apt-get install python3`. Use the standard systemd installation with data in `/var/lib/rustycast`. Resolve environment files and conflicting overrides on the VM before import. After editing systemd settings run `sudo systemctl daemon-reload`.

The destination data folder and its children must be ordinary directories on the filesystem of `/var/lib`. A separate disk mounted at `/var/lib` works. A mount on `/var/lib/rustycast` or its `media` subdirectory prevents the atomic swap. Source bind mounts work. Check they are present and readable by the service account. Symlinks and special files are rejected. Hard links are copied as separate files. File timestamps and executable bits survive the move. New files belong to the VM's RustyCast user with private permissions.

An older updater may skip the new helper on the first upgrade. Run the updated installer again for the same version or copy the helper as shown below. RustyCast 0.19 packages install `/usr/local/sbin/rustycast-migrate` with the current Linux installer. If either guest lacks it, copy the helper from the same trusted release or source checkout. For example, from the project directory on the Proxmox host:

```sh
pct push 101 deploy/linux/migrate.py /usr/local/sbin/rustycast-migrate
pct exec 101 -- chmod 755 /usr/local/sbin/rustycast-migrate
scp deploy/linux/migrate.py debian@192.168.1.30:migrate.py
ssh -t debian@192.168.1.30 'sudo install -m 755 migrate.py /usr/local/sbin/rustycast-migrate'
```

Verify the SSH host key against the VM console before sending any files. The archive contains executable modules, passwords or password hashes, active sessions and private cookies. **Treat it as a secret.** Use a trusted source, protected storage and SSH. The checksum detects transfer errors. It does not authenticate the sender or encrypt the archive.

## Migrate from the VM panel

Use this method on two trusted Linux installations running the same RustyCast release, starting with 0.19. The source must support migration too. A 0.18 server needs an upgrade or the [manual export](#export-on-the-proxmox-host) below. You need administrator access to both RustyCast panels. Use HTTPS for both panels to protect credentials and pairing codes.

1. Follow [Prepare both guests](#prepare-both-guests). Install Python 3.11+, OpenSSL and CA certificates on each guest. Run the Linux installer for the installed release again if **Administration → Migration** reports an unavailable helper. Verify that `systemctl is-active rustycast-migrate.socket` prints `active` on each host.
2. Allow the VM to reach the LXC on TCP **18443** over a private IPv4 network (10/8, 172.16/12 or 192.168/16). Restrict the port to the VM. The transfer service listens during pairing and stays available to the paired VM while recurring access is enabled. Use the actual LXC address, even if the normal panel is behind a separate reverse proxy.
3. On the VM open **Administration → Migration → Import to this server** and choose one of the following methods.
   - **One-time code** works without a trusted HTTPS certificate on the LXC. On the LXC open **Administration → Migration → Generate code**. Enter the LXC's private IPv4 address and the code on the VM. Anyone who obtains the code and can reach that port can stop the source and copy its data. The code can start one transfer and expires after ten minutes. It can also authorize recurring read access when preparing the copy.
   - **Administrator API key** or **Administrator name and password** lets the VM request the code automatically. Enter the source HTTPS origin, for example `https://radio.example.com:8443`. It must resolve directly to the LXC's private IPv4 address and present a certificate trusted by the VM. Redirects are rejected. RustyCast uses the key or a temporary login session to request the offer. A dedicated migration key can be revoked on the VM after the transfer because API keys travel with the database.
4. Select **Check connection and space**. Verify the address, estimated size and how much data is already on the VM. Choose either path.
   - **Prepare copy** leaves both installations running. It copies the library, configuration and a consistent SQLite snapshot into a private directory on the VM. No stations are activated and no switch is scheduled. You can close the panel. When ready, reconnect with a new code or your administrator credentials. The default is to [refresh the files and database every 15 minutes](#automatic-synchronization). Select **Once only** to make a single copy. **Discard prepared files** stops the schedule and removes the temporary copy.
   - **Synchronize and activate** asks for confirmation. It works with or without prior preparation. The source keeps broadcasting while the VM checks for reusable files and copies outstanding files. The final switch starts automatically at the end of this pass. Leave RustyCast running on the LXC so the helper can coordinate the stop.
5. During the final switch the helper stops the source service, snapshots SQLite including committed WAL changes and walks the library again. Only the final file list is activated. Files added or modified during the live copy are sent with the database. Removed files stay out of the new library. The VM verifies the transfer, database and active tracks before it restarts. Stop other programs that write to the library for this final pass. Allow time for the database, file checks, late changes and restart. The VM keeps its own listen address and port.
6. Sign back in with the LXC account. Save the [rollback ID](#roll-back) from the Migration tab before rebooting the VM. Check stations, schedules, EQ, music and external connections. Power off the old LXC and disable its automatic startup. The migration stops the source service and leaves the original data intact. It does not change Proxmox settings.

Files travel directly over TLS with a pinned certificate. RustyCast checks SHA256 during transfer. The VM keeps prepared files in `/var/lib/.rustycast-precopy` and reuses them via hard links. Reuse requires a matching source ID, relative path and filesystem metadata, including device, inode, size, timestamps and mode. Changed local copies are excluded. The prepared files can contain secrets. Keep this directory private and discard the copy if you abandon the migration. Transfer codes expire independently of the prepared files.

A failure during the live pass leaves the source running. If the final pass breaks after the stop but before the source commits the handoff, the helper attempts to restart the source. Reconnect to retry. If activation fails after handoff, the VM attempts to restore its previous data and the source stays stopped. Check both services before restarting either one. Use `journalctl -u 'rustycast-migrate@*' -u rustycast` for diagnostics. If you need to disable panel migration, revoke recurring access first, then run `sudo systemctl disable --now rustycast-migrate.socket` outside a migration. The command-line utility is independent.

## Automatic synchronization

Before selecting **Prepare copy**, choose **Once only** or an interval of 5, 15, 30 or 60 minutes. To enable automatic updates for an existing one-time copy, reconnect and prepare it again with an interval. Files that still match are reused. There is one pairing per guest. If a previous build only synchronized files, update both guests and prepare the copy again to authorize database access. Older grants cannot read a live database.

- The VM updates files while the source broadcasts. It checks for changes, copies new and modified files, and removes obsolete files from the staging area. After the file pass, every preparation, scheduled run and **Sync now** takes a fresh SQLite backup, including committed changes in the write-ahead log. This includes station settings, schedules, EQ, playlists, accounts and API keys. The VM keeps using its own active database until you confirm the switch.
- The first pass copies the database in full. Later passes, including the final switch, compare SHA256 hashes of 64 KiB blocks and transfer only changed blocks. Each pass still reads the whole database and reconstructs a separate file. Allow temporary space for a full SQLite snapshot on the source and a new snapshot alongside the previous one on the VM. The VM checks the digest, SQLite integrity and RustyCast tables before replacing `/var/lib/.rustycast-precopy/rustycast.db`. A failed check preserves the last verified snapshot.
- Files may change while a live backup runs. The final locked pass reconciles the latest database and music files and validates the active track paths together. Keep the prepared directory private. It contains sensitive accounts and credentials.
- On the VM, **Administration → Migration** shows the last successful copy, the verified database size and time, and the next attempt. Change the interval, choose **Paused**, or select **Sync now**. Pausing keeps the access grant. Each interval starts after the preceding attempt finishes. A failed run shows an error and retries at the next interval.
- Closing the browser or rebooting a guest keeps the schedule. Both guests run `rustycast-sync.service` only when paired. The VM checks for due work every ten seconds. The lock shared with manual migration prevents overlapping copies. The LXC checks the VM's private IP and a separate token that can refresh the files and database or revoke access. The token cannot initiate cutover. No administrator password, API key or login cookie is needed for these updates. The pairing state in `/var/lib/.rustycast-sync.json` is private to root and is excluded from the migration.
- To end access without deleting the prepared files, choose **Revoke access** on the VM. If the LXC is unreachable, revoke access there too. Revoking on the LXC alone blocks the VM's next attempt. Remove the schedule on the VM as well. Reconnect after an IP change. A new admin offer temporarily takes over the same port for up to ten minutes.
- To go live, authenticate again on the VM and confirm **Synchronize and activate**. This action alone initiates cutover. It runs a last file pass, stops the LXC service for the final snapshot and removes the recurring grant at handoff. The administrator handles IP addresses and DNS.

## Export on the Proxmox host

Preview the size and music path first. These commands run as root on the host. No SSH server is required in the LXC.

```sh
pct exec 101 -- /usr/local/sbin/rustycast-migrate export - --dry-run
df -h /var/tmp
pct exec 101 -- df -h /var/lib
ssh debian@192.168.1.30 'df -h "$HOME" /var/lib'
```

If the LXC has `media_dir = "/srv/music"` or an equivalent environment setting, append `--external-media /srv/music` to **both** export commands. This confirms that you want to copy that entire directory. Verify the mount before proceeding. The tool rejects a missing active song and leaves tracks that were already marked missing in the database.

Allow space in the LXC for a temporary copy of the database, on the host for an uncompressed archive and on the VM for the archive **plus** a full staged copy alongside its current data. Allow extra room for growth, filesystem overhead and the backup you will retain. Stop all other writers to the music library.

```sh
umask 077
work=$(mktemp -d /var/tmp/rustycast.XXXXXXXX)
echo "$work"
pct exec 101 -- /usr/local/sbin/rustycast-migrate export - > "$work/radio.tar"
```

Wait for success and save the **SHA256** printed by the exporter. Use that value on the VM. If export fails, discard the partial file. The tool tries to restart the LXC service if it was running. If the console mixes diagnostics into the archive or you prefer a file inside the container, use these commands instead, allowing room inside the LXC:

```sh
pct exec 101 -- /usr/local/sbin/rustycast-migrate export /root/radio.tar
pct pull 101 /root/radio.tar "$work/radio.tar"
```

Copy the archive from the host to a new, private path on the VM. Keep the LXC stopped after successful export so an unexpected restart cannot resume its broadcasts.

```sh
scp -p "$work/radio.tar" debian@192.168.1.30:radio.tar
```

## Verify and activate on the VM

Run these commands inside the VM. Use unused archive names. Paste the original digest at the prompt.

```sh
sudo mv -n "$HOME/radio.tar" /root/radio.tar
sudo chown root:root /root/radio.tar
sudo chmod 600 /root/radio.tar
read -r -p 'Source SHA256: ' digest
sudo rustycast-migrate import /root/radio.tar --sha256 "$digest" --dry-run
sudo rustycast-migrate import /root/radio.tar --sha256 "$digest" --replace
```

If the source was bound to an address the VM does not have, append `--listen 192.168.1.30:8000` to the import. Use your actual bind address and port. The preview checks the archive, digest, paths, architecture and available space and prints the source counts. The real import also checks SQLite integrity, compares counts and verifies every active music path in the staged copy before stopping the VM service.

**Save the rollback ID.** The tool atomically exchanges the two directories, starts RustyCast and runs its health check. An unsuccessful start or health check triggers an automatic swap back. Both trees are kept once activation starts. See `sudo journalctl -u rustycast -n 50` if activation fails.

Sign in with the original account, open the stations, verify schedules and time zones, play a few songs, and test a live stream. Check access rules and the public URL before switching DNS, the reverse proxy or the IP address. Prevent the old LXC from starting on boot. Keep the rollback directory until you have verified a separate backup. Remove private transfer copies on all machines when you are done.

## Roll back

The VM's previous directory remains under `/var/lib/.rustycast-rollback-ID/data`. Substitute the printed ID below. Repeating rollback with that ID exchanges the trees again. New changes remain with the tree in which they were made. There is no merge.

```sh
sudo rustycast-migrate rollback ID --dry-run
sudo rustycast-migrate rollback ID --replace
```

To abandon the move and resume broadcasting from the LXC, stop the migrated service on the VM first and route traffic back. On the Proxmox host run `pct exec 101 -- systemctl start rustycast` if the guest is running, or start the guest if powered off. Changes made after export on the VM will stay there.

## Fixture tests

From a checkout, run `python3 -B deploy/linux/test_migrate.py`. Tests use a temporary directory, the repository's SQLite schema and simulated service control. They cover committed WAL data, station and schedule counts, internal and external media, modules, private permissions, rollback on failed health checks, manual rollback, dry runs, corrupt archives and unsafe paths. Linux exercises the actual directory exchange. Run `python3 -B deploy/linux/test_transfer.py` on Linux for the HTTPS credential exchange, one-time TLS transfer, live preparation, last-minute edits and deletions, size and integrity checks, recurring transfers, committed and uncommitted WAL edits, block reuse, snapshot verification, pausing, retries, revocation, and failures before and after stopping the source. These tests simulate service management.

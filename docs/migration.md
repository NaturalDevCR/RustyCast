# Move RustyCast from an LXC to a VM

This procedure replaces the RustyCast data on a VM that already has the [Linux installation](installation.md#linux). It also works between two Linux servers. The manual example uses container **101**, a VM at **192.168.1.30** and the VM account **debian** with SSH and sudo access. Substitute your own values.

The source stops broadcasting during export and stays stopped on success. Schedule time for the copy, transfer and verification. The VM keeps running until the new data has passed verification. Keep the LXC intact and powered off after the transfer. The two installations share their server ID, accounts, credentials and scheduled jobs.

Use the [panel](#migrate-from-the-vm-panel) to pull the installation directly, or use the [manual export](#export-on-the-proxmox-host) to transport a file.

## What moves

- The complete SQLite database, including stations and their public pages, playlists, scheduling windows, clockwheels, DSP schedules, Auto DJ state, requests, queues, accounts, API keys, server settings, history and analysis results.
- The music library including unindexed files and empty folders. A configured external library such as a Proxmox bind mount is copied into the VM. RustyCast uses relative track paths, so the links between tracks and playlists stay intact.
- All other regular files under `/var/lib/rustycast`, including `config.toml`, modules, executable tools and cookies, pending recordings, artwork, cached files, backups and trash. The database snapshot includes committed WAL changes. Lock files and SQLite sidecars are excluded.
- The source service's `RUSTYCAST_MEDIA_DIR`, `RUSTYCAST_LISTEN`, `RUSTYCAST_ANALYSIS_THREADS` and `RUSTYCAST_MDNS` overrides are folded into the VM's configuration. If the tool rewrites `config.toml`, it keeps the original beside it. An external library becomes `media` or a new `media-import` folder if the old local library already occupies `media`.

The VM keeps its own RustyCast binary, Linux user, systemd unit, OS, IP, firewall, time zone, reverse proxy and certificates. Check both guests with `systemctl cat rustycast` and `timedatectl`. Match the time zone for stations that use the system clock. Recreate any other needed overrides, FFmpeg or external Python environments on the VM. Avoid copying systemd units or disk mounts wholesale.

## Prepare both guests

Use the same CPU architecture and a VM with the same or a newer RustyCast release. Both guests need Python 3.11 or newer with SQLite, available on Debian 12 and later with `apt-get install python3`. Use the standard systemd installation with data in `/var/lib/rustycast`. Resolve environment files and conflicting overrides on the VM before import. After editing systemd settings run `sudo systemctl daemon-reload`.

The destination data folder and its children must be ordinary directories on the filesystem of `/var/lib`. A separate disk mounted at `/var/lib` works. A mount on `/var/lib/rustycast` or its `media` subdirectory prevents the atomic swap. Source bind mounts work. Check they are present and readable by the service account. Symlinks and special files are rejected. Hard links are copied as separate files. File timestamps and executable bits survive the move. New files belong to the VM's RustyCast user with private permissions.

An older updater may skip the new helper on the first upgrade. Run the updated installer again for the same version or copy the helper as shown below. RustyCast 0.20 packages install `/usr/local/sbin/rustycast-migrate` with the current Linux installer. If either guest lacks it, copy the helper from the same trusted release or source checkout. For example, from the project directory on the Proxmox host:

```sh
pct push 101 deploy/linux/migrate.py /usr/local/sbin/rustycast-migrate
pct exec 101 -- chmod 755 /usr/local/sbin/rustycast-migrate
scp deploy/linux/migrate.py debian@192.168.1.30:migrate.py
ssh -t debian@192.168.1.30 'sudo install -m 755 migrate.py /usr/local/sbin/rustycast-migrate'
```

Verify the SSH host key against the VM console before sending any files. The archive contains executable modules, passwords or password hashes, active sessions and private cookies. **Treat it as a secret.** Use a trusted source, protected storage and SSH. The checksum detects transfer errors. It does not authenticate the sender or encrypt the archive.

## Migrate from the VM panel

Use this method on two trusted Linux installations running the same RustyCast release, starting with 0.20. The source must support migration too. A 0.19 server needs an upgrade or the [manual export](#export-on-the-proxmox-host) below. You need administrator access to both RustyCast panels. Use HTTPS for both panels to protect credentials and pairing codes.

1. Follow [Prepare both guests](#prepare-both-guests). Install Python 3.11+, OpenSSL and CA certificates on each guest. Run the Linux installer for the installed release again if **Administration → Migration** reports an unavailable helper. Verify that `systemctl is-active rustycast-migrate.socket` prints `active` on each host.
2. Allow the VM to reach the LXC on TCP **18443** over a private IPv4 network (10/8, 172.16/12 or 192.168/16). Restrict the port to the VM. The transfer service listens temporarily during pairing. Use the actual LXC address, even if the normal panel is behind a separate reverse proxy.
3. On the VM open **Administration → Migration → Import to this server** and choose one of the following methods.
   - **One-time code** works without a trusted HTTPS certificate on the LXC. On the LXC open **Administration → Migration → Generate code**. Enter the LXC's private IPv4 address and the code on the VM. Anyone who obtains the code and can reach that port can stop the source and copy its data. The code can start one transfer and expires after ten minutes.
   - **Administrator API key** or **Administrator name and password** lets the VM request the code automatically. Enter the source HTTPS origin, for example `https://radio.example.com:8443`. It must resolve directly to the LXC's private IPv4 address and present a certificate trusted by the VM. Redirects are rejected. RustyCast uses the key or a temporary login session to request the offer. A dedicated migration key can be revoked on the VM after the transfer because API keys travel with the database.
4. Select **Check connection and space**. Check the address and estimated size. The source keeps running until you confirm **Stop source and replace data**. Cancelling the preview lets the offer expire. Wait for expiry before requesting another one.
5. Allow time for the entire library to cross the network with the source stopped. The VM streams a tar archive over TLS directly into a temporary directory. It checks the pinned certificate before sending the pairing secret, then verifies SHA256, SQLite, counts and active tracks before activation. No archive is stored in the browser. The VM keeps its own listen address and port. Close the browser if needed and return to the Migration tab to check progress.
6. Sign back in with the LXC account. Save the [rollback ID](#roll-back) from the Migration tab before rebooting the VM. Check stations, schedules, EQ, music and external connections. Power off the old LXC and disable its automatic startup. The migration stops the source service and leaves the original data intact. It does not change Proxmox settings.

If the copy breaks before the source commits the handoff, the helper attempts to restart the source and discards the incomplete VM copy. Start a new transfer to retry. If activation fails after handoff, the VM attempts to restore its previous data and the source stays stopped. Check both services before restarting either one. Use `journalctl -u 'rustycast-migrate@*' -u rustycast` for diagnostics. If you need to disable panel migration, run `sudo systemctl disable --now rustycast-migrate.socket` outside a migration. The command-line utility is independent.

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

From a checkout, run `python3 -B deploy/linux/test_migrate.py`. Tests use a temporary directory, the repository's SQLite schema and simulated service control. They cover committed WAL data, station and schedule counts, internal and external media, modules, private permissions, rollback on failed health checks, manual rollback, dry runs, corrupt archives and unsafe paths. Linux exercises the actual directory exchange. Run `python3 -B deploy/linux/test_transfer.py` on Linux for the HTTPS credential exchange, one-time TLS transfer, size and integrity checks and interrupted handoff. These tests simulate service management.

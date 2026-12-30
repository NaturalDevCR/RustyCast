"""One migration per host, activated by a local systemd socket. Optional read-only synchronization."""

from contextlib import closing
import fcntl
import hashlib
import hmac
import http.client
import io
import ipaddress
import json
import os
import platform
import pwd
import re
import secrets
import shutil
import socket
import sqlite3
import ssl
import stat
import struct
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from urllib.parse import urlsplit

PORT = 18443
STATUS = Path("/run/rustycast-migrate.json")
LAN = [ipaddress.ip_network(n) for n in ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16")]
PROTOCOL = 3
DB_BLOCK = 64 * 1024
DB_BATCH = 64
BLOCK = 1024 * 1024
TTL = 600


# Outside both trees, never copied into the destination or returned by the API.
PAIR = Path("/var/lib/.rustycast-sync.json")
LOCK = Path("/run/rustycast-migrate.lock")
INTERVALS = (0, 5, 15, 30, 60)
ACTIVATIONS = ("activate", "activate_prepared")


def pairing():
    try:
        return json.loads(PAIR.read_text())
    except FileNotFoundError:
        return None


def store_pair(pair):
    with tempfile.NamedTemporaryFile(mode="w", dir=PAIR.parent, delete=False) as out:
        json.dump(pair, out)
    os.replace(out.name, PAIR)


def sync_service(action):
    subprocess.run(["systemctl", action, "rustycast-sync.service"], check=True,
                   stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL)


def interval(value):
    check(type(value) is int and value in INTERVALS, "Invalid synchronization interval")
    return value


def due(pair):
    return int(time.time()) + pair["minutes"] * 60 if pair["minutes"] else None


def public_status(report):
    pair = pairing()
    if not pair:
        return report
    report = dict(report, sync_peer=pair["address"], sync_source=pair["source"])
    if not pair["source"]:
        for key in ("minutes", "last_sync", "next_sync", "sync_error"):
            report[key] = pair.get(key)
    return report


def listen_sync(m, control, changes, pair):
    # The recurring grant is read-only. Only the destination administrator can
    # replace its own data. No network message controls the source radio.
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    with tempfile.TemporaryDirectory() as folder:
        pem = Path(folder) / "sync.pem"
        pem.write_text(pair["pem"])
        context.load_cert_chain(pem)
    with socket.create_server(("0.0.0.0", PORT)) as listener:
        while True:
            raw, (ip, _) = listener.accept()
            with raw:
                if ip != pair["address"]:
                    continue
                raw.settimeout(10)
                try:
                    with context.wrap_socket(raw, server_side=True) as conn, conn.makefile("rwb") as wire:
                        req = receive(wire)
                        if not hmac.compare_digest(
                                pair["secret"], req.get("secret", "")):
                            continue
                        if req.get("action") == "unpair":
                            send(control, phase="revoked")
                            check(receive(control).get("revoked"), "Could not revoke access")
                            try:
                                send(wire, revoked=True)
                            except OSError:
                                pass  # Revocation still takes effect after a lost acknowledgement.
                            return
                        # A file-only grant from an older version cannot read a live database.
                        if (req.get("action") != "refresh" or req.get("protocol") != PROTOCOL
                                or pair.get("protocol") != PROTOCOL):
                            continue
                        conn.settimeout(600)
                        media = m.media_path(m.config(m.DATA) | changes)
                        roots = m.sources(changes.copy(), media if not media.is_relative_to(m.DATA) else None)
                        send(wire, machine=platform.machine(), protocol=PROTOCOL, live_snapshot=True)
                        server, files = live_list(m, roots, wire)
                        if receive(wire).get("ready") is not True:
                            continue
                        send_live(wire, files)
                        if req.get("live_snapshot") is True:
                            send_snapshot(m, wire, control, changes, server, files)
                            return
                        live_database(m, wire)
                        if receive(wire).get("copied") is True:
                            send(wire, prepared=True)
                except (ValueError, KeyError, TypeError, OSError, sqlite3.Error):
                    # A disconnected VM can retry with the same read-only grant.
                    continue


def refresh_once(m, pair, reply):
    request = {"action": "refresh", "address": pair["address"], "code": pair["code"]}
    try:
        check(pair.get("protocol") == PROTOCOL, "Prepare again to authorize database synchronization")
        transfer_job(m, request, reply)
    except Exception as error:
        pair["sync_error"] = str(error)[:300]
        save(phase="prepared")
    else:
        pair["last_sync"] = int(time.time())
        pair.pop("sync_error", None)
    pair["next_sync"] = due(pair)
    store_pair(pair)


def tick(m):
    # Re-read the schedule under the CLI/panel lock. A due timer never races a
    # manual activation, a discard, a pause or a refresh that took a long time.
    with LOCK.open("a") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return
        pair = pairing()
        if pair and not pair["source"] and pair["next_sync"] and pair["next_sync"] <= time.time():
            refresh_once(m, pair, lambda **result: None)


def sync_daemon(m):
    os.umask(0o077)
    check(os.geteuid() == 0 and m.DATA.is_dir() and m.DATA.resolve() == m.DATA,
          "Expected standard Linux installation")
    pair = pairing()
    if not pair:
        return
    if pair["source"]:
        supervise(m, {"action": "listen", "pair": pair}, pwd.getpwnam("rustycast"),
                  m.environment(), None, None)
        return
    while PAIR.exists():
        tick(m)
        time.sleep(10)


def check(condition, message):
    if not condition:
        raise ValueError(message)


def address(value):
    ip = ipaddress.IPv4Address(value)
    check(any(ip in net for net in LAN), "Use a private IPv4 address")
    return str(ip)


def send(stream, **message):
    stream.write(json.dumps(message).encode() + b"\n")
    stream.flush()


def receive(stream):
    line = stream.readline(8194)
    check(line.endswith(b"\n") and len(line) <= 8193, "Incomplete migration response")
    data = json.loads(line)
    check(isinstance(data, dict), "Invalid migration response")
    return data


def authorize(request):
    """Exchange a key or a login for a short-lived offer. Never follow redirects."""
    url = urlsplit(request["address"])
    check(url.scheme == "https" and url.hostname and url.username is None
          and url.path in ("", "/") and not url.query and not url.fragment,
          "Enter the HTTPS origin of the source")
    ip = address(socket.gethostbyname(url.hostname))
    port = url.port or 443

    def post(route, body, headers):
        # Use the same validated address for the API and the data connection.
        conn = http.client.HTTPSConnection(url.hostname, port, timeout=25)
        try:
            raw = socket.create_connection((ip, port), timeout=25)
            conn.sock = ssl.create_default_context().wrap_socket(raw, server_hostname=url.hostname)
            conn.request("POST", "/api/v1/" + route, json.dumps(body),
                         {"Content-Type": "application/json", "X-RustyCast": "1", **headers})
            reply = conn.getresponse()
            check(reply.status in (200, 204), f"Source rejected {route} (HTTP {reply.status})")
            cookie = reply.getheader("Set-Cookie", "").split(";")[0]
            return json.loads(reply.read(16384) or b"{}"), cookie
        finally:
            conn.close()

    credential = request["credential"]
    if request["method"] == "password":
        account, cookie = post("login", {"name": request["name"], "password": credential}, {})
        check(cookie.startswith("rustycast_session="), "Missing login session")
        headers = {"Cookie": cookie}
        try:
            check(account["role"] == "admin", "Administrator access required")
            result, _ = post("migration", {"action": "offer"}, headers)
        finally:
            post("logout", {}, headers)
    else:
        check(request["method"] == "key" and re.fullmatch(r"[!-~]+", credential), "Invalid API key")
        result, _ = post("migration", {"action": "offer"}, {"Authorization": "Bearer " + credential})
    check(result.get("phase") == "offering", "The source could not open an offer")
    return ip, result["code"]


def certificate():
    with tempfile.TemporaryDirectory() as tmp:
        key, cert = Path(tmp) / "key", Path(tmp) / "cert"
        subprocess.run(["/usr/bin/openssl", "req", "-x509", "-newkey", "ec",
                        "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes", "-days", "3650",
                        "-subj", "/CN=rustycast-migration", "-keyout", key, "-out", cert],
                       check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(cert, key)
        fingerprint = hashlib.sha256(ssl.PEM_cert_to_DER_cert(cert.read_text())).hexdigest()
        return context, fingerprint, cert.read_text() + key.read_text()


class Sender:
    def __init__(self, stream):
        self.stream = stream

    def write(self, block):
        self.stream.write(struct.pack("!I", len(block)))
        self.stream.write(block)

    def flush(self):
        self.stream.flush()


class Receiver:
    """Stream directly to staging, keeping one block in memory and no second music copy."""

    def __init__(self, stream, limit, progress):
        self.stream = stream
        self.limit = limit
        self.progress = progress
        self.digest = hashlib.sha256()
        self.remaining = self.size = self.last = 0
        self.done = False

    def read(self, length):
        if self.done:
            return b""
        if not self.remaining:
            header = self.stream.read(4)
            check(len(header) == 4, "Truncated migration")
            self.remaining, = struct.unpack("!I", header)
            if not self.remaining:
                self.done = True
                return b""
            check(self.remaining <= BLOCK and self.size + self.remaining <= self.limit,
                  "Source exceeded the declared transfer size")
        chunk = self.stream.read(min(length, self.remaining))
        check(chunk, "Truncated migration")
        self.remaining -= len(chunk)
        self.digest.update(chunk)
        self.size += len(chunk)
        if time.monotonic() - self.last >= 2:
            self.last = time.monotonic()
            self.progress(self.size)
        return chunk

    def verify(self):
        while self.read(BLOCK):
            pass
        meta = receive(self.stream)
        check(hmac.compare_digest(self.digest.hexdigest(), meta["sha256"]),
              "Migration checksum mismatch")
        return meta


def send_database(wire, snapshot):
    """Send a standalone SQLite snapshot, reusing equal blocks at the same offsets."""
    size = snapshot.stat().st_size
    send(wire, database_bytes=size)
    digest = hashlib.sha256()
    with snapshot.open("rb") as source:
        for start in range(0, size, DB_BATCH * DB_BLOCK):
            blocks = [source.read(DB_BLOCK) for _ in range(start, min(size, start + DB_BATCH * DB_BLOCK), DB_BLOCK)]
            send(wire, hashes=[hashlib.sha256(block).hexdigest() for block in blocks])
            need = receive(wire)["need"]
            check(isinstance(need, list) and len(need) == len(blocks), "Invalid database request")
            for block, wanted in zip(blocks, need):
                digest.update(block)
                if wanted:
                    wire.write(block)
            wire.flush()
    send(wire, sha256=digest.hexdigest())


def live_database(m, wire):
    with tempfile.TemporaryDirectory() as tmp:
        snapshot = Path(tmp) / m.DB
        m.snapshot_database(snapshot)
        send_database(wire, snapshot)


def receive_database(wire, previous, target, control, final=False):
    """Always reconstruct in a separate file. Never read the VM's running database."""
    size = receive(wire)["database_bytes"]
    check(type(size) is int and 0 < size < shutil.disk_usage(target.parent).free,
          "Insufficient space for database snapshot")
    digest = hashlib.sha256()
    phase = "syncing" if final else "database"
    last = 0
    try:
        old = os.fdopen(os.open(previous, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb")
    except FileNotFoundError:
        old = io.BytesIO()
    with old, target.open("xb") as out:
        for start in range(0, size, DB_BATCH * DB_BLOCK):
            if time.monotonic() - last >= 2:
                send(control, phase=phase, bytes=start, total=size)
                last = time.monotonic()
            offsets = range(start, min(size, start + DB_BATCH * DB_BLOCK), DB_BLOCK)
            hashes = receive(wire)["hashes"]
            check(isinstance(hashes, list) and len(hashes) == len(offsets), "Invalid database block list")
            blocks = []
            for offset, expected in zip(offsets, hashes):
                length = min(DB_BLOCK, size - offset)
                block = old.read(length)
                blocks.append(block if len(block) == length and hashlib.sha256(block).hexdigest() == expected else None)
            send(wire, need=[block is None for block in blocks])
            for offset, block in zip(offsets, blocks):
                if block is None:
                    length = min(DB_BLOCK, size - offset)
                    block = wire.read(length)
                    check(len(block) == length, "Truncated database transfer")
                digest.update(block)
                out.write(block)
        check(hmac.compare_digest(digest.hexdigest(), receive(wire)["sha256"]),
              "Database checksum mismatch")
        out.flush()
        os.fsync(out.fileno())
    return size


def stamp(st):
    return [st.st_dev, st.st_ino, st.st_size, st.st_mtime_ns, st.st_ctime_ns, st.st_mode]


def file_key(server, rel, st):
    raw = json.dumps([server, str(rel), stamp(st)]).encode()
    return hashlib.sha256(raw).hexdigest()


def live_list(m, roots, wire):
    # A second walk during activation reconciles changes made during this live pass.
    db = m.DATA / m.DB
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as conn:
        server = conn.execute("SELECT value FROM setting WHERE key='server_id'").fetchone()[0]
    total = db.stat().st_size
    try:
        total += (m.DATA / (m.DB + "-wal")).stat().st_size
    except FileNotFoundError:
        pass
    result = {}
    batch = []
    for path, rel in m.files(roots, live=True):
        try:
            st = path.lstat()
        except FileNotFoundError:
            continue
        total += st.st_size + 2048
        if not stat.S_ISREG(st.st_mode):
            continue
        key = file_key(server, rel, st)
        result[key] = (path, st)
        batch.append([key, st.st_size])
        if len(batch) == 64:
            send(wire, files=batch)
            batch = []
    if batch:
        send(wire, files=batch)
    send(wire, total=total)
    return server, result


def send_live(wire, files):
    # One request per batch, even for a library with many small files.
    keys = list(files)
    for start in range(0, len(keys), 64):
        batch = keys[start:start + 64]
        needed = receive(wire)["need"]
        check(len(needed) == len(batch), "Invalid live copy request")
        for key, wanted in zip(batch, needed):
            if not wanted:
                continue
            path, expected = files[key]
            sender = Sender(wire)
            digest = hashlib.sha256()
            stable = False
            try:
                with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as src:
                    remaining = expected.st_size
                    if stamp(os.fstat(src.fileno())) == stamp(expected):
                        while remaining:
                            block = src.read(min(BLOCK, remaining))
                            if not block:
                                break
                            remaining -= len(block)
                            digest.update(block)
                            sender.write(block)
                        stable = not remaining and stamp(os.fstat(src.fileno())) == stamp(expected)
            except (FileNotFoundError, IsADirectoryError):
                pass
            wire.write(bytes(4))
            if not stable:
                del files[key]
            send(wire, sha256=digest.hexdigest(), stable=stable,
                 executable=bool(expected.st_mode & 0o111), mtime=expected.st_mtime_ns)


def cache_dir(m):
    return m.DATA.parent / ".rustycast-precopy"


def intact(path, saved):
    try:
        st = path.lstat()
        return stat.S_ISREG(st.st_mode) and stamp(st) == saved
    except FileNotFoundError:
        return False


def compare(wire, cache):
    files = {}
    while True:
        group = receive(wire)
        if "total" in group:
            total = group["total"]
            break
        for key, size in group["files"]:
            check(re.fullmatch("[0-9a-f]{64}", key) and key not in files
                  and type(size) is int and size >= 0, "Invalid file list")
            files[key] = size
    check(type(total) is int and total >= sum(files.values()) and total > 0, "Invalid size")
    index = cache / "index.json"
    previous = json.loads(index.read_text()) if index.is_file() else {}
    ready = {k: previous[k] for k in files if k in previous and intact(cache / k, previous[k])}
    return total, files, ready


def receive_live(wire, cache, files, ready, control, total, phase):
    # Only a verified, stable file is eligible for the final archive. Never modify the
    # running library. Keep the private cache across browser sessions and retries.
    for path in cache.iterdir():
        if re.fullmatch("[0-9a-f]{64}", path.name) and path.name not in ready:
            path.unlink()
    partial = cache / "partial"
    partial.unlink(missing_ok=True)
    keys = list(files)
    done = last = 0

    def progress(n):
        nonlocal last
        if time.monotonic() - last >= 2:
            send(control, phase=phase, bytes=done + n, total=total)
            last = time.monotonic()

    for start in range(0, len(keys), 64):
        batch = keys[start:start + 64]
        send(wire, need=[key not in ready for key in batch])
        for key in batch:
            if key not in ready:
                data = Receiver(wire, files[key], progress)
                with partial.open("xb") as out:
                    while chunk := data.read(BLOCK):
                        out.write(chunk)
                meta = data.verify()
                if meta.get("stable") is True and data.size == files[key]:
                    path = cache / key
                    partial.chmod(0o700 if meta["executable"] else 0o600)
                    os.utime(partial, ns=(meta["mtime"], meta["mtime"]))
                    partial.replace(path)
                    ready[key] = stamp(path.stat())
                else:
                    partial.unlink()
            done += files[key]
            progress(0)
    with partial.open("x") as out:
        json.dump(ready, out)
    partial.replace(cache / "index.json")
    return sum(files[k] for k in ready)


def send_snapshot(m, wire, control, changes, server, files):
    """Export a fresh SQLite read view and file manifest without stopping the radio."""
    check(receive(wire).get("copied") is True, "Live copy interrupted")

    def reference(rel, st):
        key = file_key(server, rel, st)
        return key if key in files else None

    with tempfile.TemporaryDirectory() as tmp:
        changes = changes.copy()
        media = m.media_path(m.config(m.DATA) | changes)
        roots = m.sources(changes, media if not media.is_relative_to(m.DATA) else None)
        digest = m.pack(Sender(wire), roots, changes, Path(tmp) / m.DB, reference,
                        send_db=lambda path: send_database(wire, path))
        wire.write(bytes(4))
        send(wire, sha256=digest)
        check(receive(wire).get("verified") is True, "Destination did not verify")
        send(control, phase="revoked")
        check(receive(control).get("revoked"), "Could not revoke access")
        try:
            send(wire, activate=True)
        except OSError:
            # The grant is gone. Exit the listener even if the final acknowledgement is lost.
            return


def offer(m, control, changes):
    media = m.media_path(m.config(m.DATA) | changes)
    roots = m.sources(changes.copy(), media if not media.is_relative_to(m.DATA) else None)
    check(not (m.DATA / m.DB).is_symlink(), "Invalid database path")
    context, fingerprint, pem = certificate()
    secret = secrets.token_hex(24)
    with socket.create_server(("0.0.0.0", PORT)) as listener:
        deadline = time.monotonic() + TTL
        send(control, phase="offering", code=f"{fingerprint}.{secret}")
        while time.monotonic() < deadline:
            listener.settimeout(max(0.1, deadline - time.monotonic()))
            try:
                raw, (ip, _) = listener.accept()
            except TimeoutError:
                break
            with raw:
                raw.settimeout(8)
                try:
                    address(ip)
                    conn = context.wrap_socket(raw, server_side=True)
                except (ValueError, OSError):
                    continue
                with conn, conn.makefile("rwb") as wire:
                    try:
                        req = receive(wire)
                        if not hmac.compare_digest(secret, req.get("secret", "")):
                            continue
                    except (ValueError, TypeError, OSError):
                        continue
                    check(time.monotonic() < deadline, "Offer expired")
                    conn.settimeout(600)
                    if req.get("protocol") != PROTOCOL:
                        continue
                    send(wire, machine=platform.machine(), protocol=PROTOCOL, live_snapshot=True)
                    server, files = live_list(m, roots, wire)
                    if req.get("action") != "prepare" or receive(wire).get("ready") is not True:
                        continue
                    listener.close()
                    send_live(wire, files)
                    if req.get("live_snapshot") is True:
                        send_snapshot(m, wire, control, changes, server, files)
                        return
                    live_database(m, wire)
                    check(receive(wire).get("copied") is True, "Live copy interrupted")
                    if req.get("recurring") is True:
                        token = secrets.token_hex(24)
                        send(control, phase="grant", address=ip, secret=token, pem=pem)
                        check(receive(control).get("granted"), "Cannot enable synchronization")
                        send(wire, prepared=True, token=token)
                    else:
                        send(wire, prepared=True)
                    send(control, phase="released")
                    return
        send(control, phase="expired")


def incoming(m, control, request, stage, user):
    activating = request["action"] in ACTIVATIONS
    copy = activating or request["action"] in ("prepare", "refresh", "unpair")
    if copy or request["method"] == "code":
        ip = address(request["address"])
        code = request["code" if copy else "credential"]
    else:
        ip, code = authorize(request)
    check(re.fullmatch(r"[0-9a-f]{64}\.[0-9a-f]{48}", code), "Invalid pairing code")
    fingerprint, secret = code.split(".")
    # The offer pins the ephemeral certificate. Do not send the secret before checking it.
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    context.check_hostname = False
    context.verify_mode = ssl.CERT_NONE
    with socket.create_connection((ip, PORT), timeout=5 if request["action"] == "unpair" else 10) as raw, context.wrap_socket(raw) as conn:
        check(hmac.compare_digest(hashlib.sha256(conn.getpeercert(True)).hexdigest(), fingerprint),
              "Pairing certificate mismatch")
        with conn.makefile("rwb") as wire:
            recurring = request["action"] == "prepare" and bool(request.get("minutes"))
            # Never send the legacy "pull" command, even to a 0.19.0 source.
            action = {"activate": "prepare", "activate_prepared": "refresh"}.get(
                request["action"], request["action"])
            send(wire, secret=secret, action=action, protocol=PROTOCOL, recurring=recurring,
                 live_snapshot=activating)
            if request["action"] == "unpair":
                check(receive(wire).get("revoked") is True, "Source did not confirm revocation")
                send(control, phase="revoked")
                return
            conn.settimeout(600 if copy else 100)
            info = receive(wire)
            check(info["machine"] == platform.machine() and info["protocol"] == PROTOCOL,
                  "Incompatible source")
            if activating:
                check(info.get("live_snapshot") is True,
                      "Update the source migration helper and restart rustycast-sync.service")
            cache = cache_dir(m)
            total, files, ready = compare(wire, cache)
            free = shutil.disk_usage(m.DATA.parent).free
            reusable = sum(files[k] for k in ready)
            check(total - reusable < free - 64 * BLOCK,
                  "Insufficient space on VM")
            if not copy:
                send(control, phase="preview", total=total, bytes=reusable, address=ip, code=code)
                return
            listen = m.config(m.DATA).get("listen", "0.0.0.0:8000")
            phase = "copying" if activating else "preparing"
            send(control, phase=phase, bytes=0, total=total)
            send(wire, ready=True)
            cached = receive_live(wire, cache, files, ready, control, total, phase)
            if request["action"] in ("prepare", "refresh"):
                # Preserve the last verified database even if the connection fails after
                # transferring the last block. This directory is on the same filesystem.
                with tempfile.TemporaryDirectory(dir=cache) as tmp:
                    db = Path(tmp) / m.DB
                    size = receive_database(wire, cache / m.DB, db, control)
                    m.inventory(db)
                    send(wire, copied=True)
                    result = receive(wire)
                    check(result.get("prepared") is True, "Live copy interrupted")
                    db.replace(cache / m.DB)
                if recurring:
                    token = result.get("token", "")
                    check(re.fullmatch("[0-9a-f]{48}", token), "Source does not support recurring copies")
                    send(control, phase="schedule", code=f"{fingerprint}.{token}")
                send(control, phase="prepared", bytes=cached + size, address=ip)
                return
            check(all(intact(cache / k, v) for k, v in ready.items()),
                  "Files changed during the live copy. Retry synchronization")
            free = shutil.disk_usage(m.DATA.parent).free
            check(total - cached < free - 64 * BLOCK, "Insufficient space on VM")
            send(control, phase="syncing")
            send(wire, copied=True)

            def reuse(key, target):
                check(key in ready and intact(cache / key, ready.pop(key)), "Invalid cached file")
                os.link(cache / key, target, follow_symlinks=False)

            receive_database(wire, cache / m.DB, stage / m.DB, control, final=True)
            data = Receiver(wire, shutil.disk_usage(stage).free,
                            lambda n: send(control, phase="syncing", bytes=n))
            m.extract(data, stage, user, listen, data.limit, reuse, synced_db=True)
            send(control, phase="verifying")
            data.verify()
            send(wire, verified=True)
            check(receive(wire).get("activate") is True, "Source did not confirm the snapshot")
            send(control, phase="activate")


def save(**message):
    tmp = STATUS.with_suffix(".tmp")
    tmp.write_text(json.dumps(message), encoding="utf-8")
    tmp.replace(STATUS)


def worker(m, sock, user, request, changes, stage):
    # No network, archive parsing or file reads in the privileged supervisor.
    os.initgroups(user.pw_name, user.pw_gid)
    os.setgid(user.pw_gid)
    os.setuid(user.pw_uid)
    with sock.makefile("rwb") as control:
        try:
            if request["action"] == "offer":
                offer(m, control, changes)
            elif request["action"] == "listen":
                listen_sync(m, control, changes, request["pair"])
            else:
                incoming(m, control, request, stage, user)
        except Exception as error:
            # Do not reflect request bodies, login responses or remote filenames to the journal.
            reason = str(error) if type(error) is ValueError else type(error).__name__
            if isinstance(error, ssl.SSLCertVerificationError):
                reason = "Untrusted HTTPS certificate. Use a one-time code instead"
            elif isinstance(error, (ConnectionError, TimeoutError, socket.gaierror)):
                reason = "Check the address, port 18443 and pairing code expiry"
            send(control, phase="failed", error=reason[:300])


def supervise(m, request, user, changes, root, reply):
    action = request["action"]
    stage = root / "data" if root else None
    if stage:
        stage.mkdir()
        os.chown(stage, user.pw_uid, user.pw_gid)
        root.chmod(0o711)
    parent, child = socket.socketpair()
    pid = os.fork()
    if pid == 0:
        parent.close()
        try:
            worker(m, child, user, request, changes, stage)
        finally:
            os._exit(0)
    child.close()
    try:
        with parent, parent.makefile("rwb") as control:
            while True:
                result = receive(control)
                phase = result["phase"]
                if phase == "failed":
                    raise ValueError(result["error"])
                if action == "offer":
                    if phase == "offering":
                        save(phase=phase)
                        reply(**result)
                    elif phase == "grant":
                        store_pair(dict(source=True, protocol=PROTOCOL, address=address(result["address"]),
                                        secret=result["secret"], pem=result["pem"]))
                        send(control, granted=True)
                    elif phase in ("expired", "released"):
                        save(phase="idle")
                        return
                    elif phase == "revoked":
                        PAIR.unlink(missing_ok=True)
                        save(phase="idle")
                        send(control, revoked=True)
                        return
                    else:
                        raise ValueError("Invalid export state")
                elif action == "probe" and phase == "preview":
                    reply(**public_status(result))
                    return
                elif action == "listen" and phase == "revoked":
                    PAIR.unlink(missing_ok=True)
                    send(control, revoked=True)
                    return
                elif action == "unpair" and phase == "revoked":
                    return
                elif action == "prepare" and phase == "schedule":
                    pair = dict(source=False, protocol=PROTOCOL, address=address(request["address"]), code=result["code"],
                                minutes=interval(request["minutes"]), last_sync=int(time.time()))
                    pair["next_sync"] = due(pair)
                    store_pair(pair)
                    sync_service("start")
                elif action in ("prepare", "refresh") and phase == "prepared":
                    save(**result)
                    return
                elif action in (*ACTIVATIONS, "prepare", "refresh") and phase in ("preparing", "database", "copying", "syncing", "verifying"):
                    save(**result)
                    reply(**result)
                elif action in ACTIVATIONS and phase == "activate":
                    return
                else:
                    raise ValueError("Invalid migration state")
    finally:
        os.waitpid(pid, 0)


def disconnect(m, pair):
    # Drop the local grant even when the other guest is offline.
    sync_service("stop")
    PAIR.unlink(missing_ok=True)
    if not pair["source"]:
        try:
            request = dict(action="unpair", address=pair["address"], code=pair["code"])
            supervise(m, request, pwd.getpwnam("rustycast"), {}, None, None)
        except Exception:
            return "Source unreachable. Revoke access on the source too"
    return None


def job(m, request, reply):
    action = request["action"]
    pair = pairing()
    if action in ("unpair", "discard"):
        warning = disconnect(m, pair) if pair else None
        cache = cache_dir(m)
        if action == "discard" and cache.exists():
            shutil.rmtree(cache)
        result = dict(phase="prepared" if (cache / "index.json").is_file() else "idle",
                      sync_error=warning)
        save(**result)
        reply(**result)
        return
    if action in ("schedule", "refresh"):
        check(pair and not pair["source"], "Prepare a recurring copy first")
        if action == "schedule":
            pair["minutes"] = interval(request["minutes"])
            pair["next_sync"] = due(pair)
            store_pair(pair)
            sync_service("start")
        else:
            refresh_once(m, pair, reply)
        reply(**public_status({"phase": "prepared"}))
        return
    if action == "offer":
        # A fresh ten-minute admin offer takes over the same port. An existing
        # read-only grant can never be used to log in to this listener.
        check(not pair or pair["source"], "Disconnect the current destination first")
        if pair:
            sync_service("stop")
        try:
            transfer_job(m, request, reply)
        finally:
            if PAIR.exists():
                sync_service("start")
        return
    if action == "activate_prepared":
        check(pair and not pair["source"] and pair.get("protocol") == PROTOCOL,
              "Prepare a recurring copy first")
        cache = cache_dir(m)
        check((cache / "index.json").is_file() and (cache / m.DB).is_file(),
              "Prepare a verified copy first")
        request = dict(action=action, address=request["address"], code=pair["code"],
                       replace=request.get("replace"))
    check(action in ("probe", "prepare", *ACTIVATIONS), "Unknown migration action")
    if pair:
        check(not pair["source"], "Revoke the current export first")
        if action != "probe":
            check(pair["address"] == request["address"], "Disconnect the current source first")
    if action == "prepare":
        interval(request.get("minutes") or 0)
        check(not pair or request.get("minutes"), "Disconnect recurring synchronization first")
    transfer_job(m, request, reply)


def transfer_job(m, request, reply):
    action = request["action"]
    cache = cache_dir(m)
    changes = m.environment()
    user = pwd.getpwnam("rustycast")
    if action != "offer":
        check(not changes, "Remove destination service overrides first")
        m.check_mounts()
    root = None
    if action in ACTIVATIONS:
        check(request.get("replace") is True, "Confirm replacement first")
    if action in ("prepare", "refresh", *ACTIVATIONS):
        if not cache.exists():
            cache.mkdir(mode=0o700)
            os.chown(cache, user.pw_uid, user.pw_gid)
        check(not cache.is_symlink() and cache.is_dir() and cache.stat().st_uid == user.pw_uid
              and not cache.stat().st_mode & 0o077, "Unsafe migration cache")
    if action in ACTIVATIONS:
        root = Path(tempfile.mkdtemp(dir=m.DATA.parent, prefix=m.PREFIX))
    try:
        supervise(m, request, user, changes, root, reply)
    except BaseException:
        if root:
            shutil.rmtree(root)
        raise
    if root:
        # End scheduled reads before replacing the destination, even if startup fails.
        PAIR.unlink(missing_ok=True)
        root.chmod(0o700)
        previous = root / "data"
        check(not previous.is_symlink() and previous.is_dir(), "Invalid staging directory")
        rollback = root.name.removeprefix(m.PREFIX)
        save(phase="activating", rollback=rollback)
        try:
            m.activate(previous)
        except Exception as error:
            raise ValueError("Activation failed. Check the VM. The source is still running.") from error
        save(phase="complete", rollback=rollback)
        # The active tree now owns the links. Keep potentially slow cleanup out of the outage.
        try:
            shutil.rmtree(cache)
        except OSError as error:
            m.log(f"Could not remove prepared files: {error}")


def panel(m):
    os.umask(0o077)
    answered = False

    def reply(**result):
        nonlocal answered
        if not answered:
            answered = True
            if result.get("phase") == "prepared":
                try:
                    db = (cache_dir(m) / m.DB).lstat()
                    if stat.S_ISREG(db.st_mode):
                        result.update(database_bytes=db.st_size, database_at=int(db.st_mtime))
                except FileNotFoundError:
                    pass
            send(sys.stdout.buffer, **result)

    request = receive(sys.stdin.buffer)
    with LOCK.open("a") as lock:
        if request.get("action") == "status":
            report = json.loads(STATUS.read_text()) if STATUS.exists() else {"phase": "idle"}
            if report["phase"] == "idle" and (cache_dir(m) / "index.json").is_file():
                report = {"phase": "prepared"}
            if report["phase"] in ("offering", "preparing", "database", "copying", "syncing", "verifying", "activating"):
                # If the helper died, let an administrator retry instead of polling forever.
                try:
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError:
                    pass
                else:
                    report = {"phase": "failed", "error": "Migration interrupted"}
                    save(**report)
            reply(**public_status(report))
            return
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            reply(**public_status(dict(phase="failed", error="A migration or temporary offer is already active")))
            return
        try:
            check(m.DATA.is_dir() and m.DATA.resolve() == m.DATA, "Expected standard installation")
            job(m, request, reply)
        except Exception as error:
            message = str(error)[:300] or "Migration interrupted"
            if answered:
                save(phase="failed", error=message)
            else:
                reply(**public_status(dict(phase="failed", error=message)))

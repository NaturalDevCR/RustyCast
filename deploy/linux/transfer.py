"""One migration per host, activated by a local systemd socket. No permanent TCP listener."""

import fcntl
import hashlib
import hmac
import http.client
import ipaddress
import json
import os
import platform
import pwd
import re
import secrets
import shutil
import socket
import ssl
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
BLOCK = 1024 * 1024
TTL = 600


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
                        "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes", "-days", "1",
                        "-subj", "/CN=rustycast-migration", "-keyout", key, "-out", cert],
                       check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(cert, key)
        fingerprint = hashlib.sha256(ssl.PEM_cert_to_DER_cert(cert.read_text())).hexdigest()
        return context, fingerprint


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
            self.remaining, = struct.unpack("!I", self.stream.read(4))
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
        check(hmac.compare_digest(self.digest.hexdigest(), receive(self.stream)["sha256"]),
              "Migration checksum mismatch")


def offer(m, control, changes):
    media = m.media_path(m.config(m.DATA) | changes)
    roots = m.sources(changes, media if not media.is_relative_to(m.DATA) else None)
    check(not (m.DATA / m.DB).is_symlink(), "Invalid database path")
    context, fingerprint = certificate()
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
                    size = (m.DATA / m.DB).stat().st_size
                    wal = m.DATA / (m.DB + "-wal")
                    if wal.is_file():
                        size += wal.stat().st_size
                    for path, _ in m.files(roots):
                        size += path.stat().st_size + 2048
                    send(wire, machine=platform.machine(), total=size, protocol=1)
                    if req.get("action") != "pull" or receive(wire).get("ready") is not True:
                        continue
                    listener.close()
                    send(control, phase="stop")
                    check(receive(control).get("stopped"), "Cannot stop source")
                    with (m.DATA / "lock").open("a") as lock, tempfile.TemporaryDirectory() as tmp:
                        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                        digest = m.pack(Sender(wire), roots, changes, Path(tmp) / m.DB)
                        wire.write(bytes(4))
                        send(wire, sha256=digest)
                        check(receive(wire).get("verified") is True, "Destination did not verify")
                        # Commit to leaving the source off before allowing activation on the VM.
                        send(control, phase="commit")
                        check(receive(control).get("committed"), "Cutover failed")
                        send(wire, activate=True)
                    return
        send(control, phase="expired")


def incoming(m, control, request, stage, user):
    pull = request["action"] == "pull"
    if pull or request["method"] == "code":
        ip = address(request["address"])
        code = request["code" if pull else "credential"]
    else:
        ip, code = authorize(request)
    check(re.fullmatch(r"[0-9a-f]{64}\.[0-9a-f]{48}", code), "Invalid pairing code")
    fingerprint, secret = code.split(".")
    # The offer pins the ephemeral certificate. Do not send the secret before checking it.
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    context.check_hostname = False
    context.verify_mode = ssl.CERT_NONE
    with socket.create_connection((ip, PORT), timeout=10) as raw, context.wrap_socket(raw) as conn:
        check(hmac.compare_digest(hashlib.sha256(conn.getpeercert(True)).hexdigest(), fingerprint),
              "Pairing certificate mismatch")
        with conn.makefile("rwb") as wire:
            send(wire, secret=secret, action=request["action"])
            conn.settimeout(600 if pull else 75)
            info = receive(wire)
            check(info["machine"] == platform.machine() and info["protocol"] == 1,
                  "Incompatible source")
            total = info["total"]
            free = shutil.disk_usage(m.DATA.parent).free
            check(type(total) is int and 0 < total < free - 64 * BLOCK,
                  "Insufficient space on VM")
            if not pull:
                send(control, phase="preview", total=total, address=ip, code=code)
                return
            listen = m.config(m.DATA).get("listen", "0.0.0.0:8000")
            send(control, phase="copying", bytes=0, total=total)
            send(wire, ready=True)
            data = Receiver(wire, min(total + 64 * BLOCK, free),
                            lambda n: send(control, phase="copying", bytes=n, total=total))
            m.extract(data, stage, user, listen, data.limit)
            send(control, phase="verifying")
            data.verify()
            send(wire, verified=True)
            check(receive(wire).get("activate") is True, "Source did not complete cutover")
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
    restart = False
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
                    elif phase == "expired":
                        save(phase="idle")
                        return
                    elif phase == "stop":
                        restart = True
                        m.service("stop")
                        send(control, stopped=True)
                    elif phase == "commit" and restart:
                        save(phase="exported")
                        restart = False
                        send(control, committed=True)
                        return
                    else:
                        raise ValueError("Invalid export state")
                elif action == "probe" and phase == "preview":
                    reply(**result)
                    return
                elif action == "pull" and phase in ("copying", "verifying"):
                    save(**result)
                    reply(**result)
                elif action == "pull" and phase == "activate":
                    return
                else:
                    raise ValueError("Invalid migration state")
    finally:
        try:
            os.waitpid(pid, 0)
        finally:
            if restart:
                m.service("start")


def job(m, request, reply):
    action = request["action"]
    check(action in ("probe", "pull", "offer"), "Unknown migration action")
    changes = m.environment()
    user = pwd.getpwnam("rustycast")
    if action != "offer":
        check(not changes, "Remove destination service overrides first")
        m.check_mounts()
    root = None
    if action == "pull":
        check(request.get("replace") is True, "Confirm replacement first")
        root = Path(tempfile.mkdtemp(dir=m.DATA.parent, prefix=m.PREFIX))
    try:
        supervise(m, request, user, changes, root, reply)
    except BaseException:
        if root:
            shutil.rmtree(root)
        raise
    if root:
        root.chmod(0o700)
        previous = root / "data"
        check(not previous.is_symlink() and previous.is_dir(), "Invalid staging directory")
        rollback = root.name.removeprefix(m.PREFIX)
        save(phase="activating", rollback=rollback)
        try:
            m.activate(previous)
        except Exception as error:
            raise ValueError("Activation failed. Check the VM and source before restarting.") from error
        save(phase="complete", rollback=rollback)


def panel(m):
    os.umask(0o077)
    answered = False

    def reply(**result):
        nonlocal answered
        if not answered:
            answered = True
            send(sys.stdout.buffer, **result)

    request = receive(sys.stdin.buffer)
    with open("/run/rustycast-migrate.lock", "a") as lock:
        if request.get("action") == "status":
            report = json.loads(STATUS.read_text()) if STATUS.exists() else {"phase": "idle"}
            if report["phase"] in ("offering", "copying", "verifying", "activating"):
                # If the helper died, let an administrator retry instead of polling forever.
                try:
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError:
                    pass
                else:
                    report = {"phase": "failed", "error": "Migration interrupted"}
                    save(**report)
            reply(**report)
            return
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            reply(phase="failed", error="A migration or temporary offer is already active")
            return
        try:
            check(m.DATA.is_dir() and m.DATA.resolve() == m.DATA, "Expected standard installation")
            job(m, request, reply)
        except Exception as error:
            message = str(error)[:300] or "Migration interrupted"
            if answered:
                save(phase="failed", error=message)
            else:
                reply(phase="failed", error=message)

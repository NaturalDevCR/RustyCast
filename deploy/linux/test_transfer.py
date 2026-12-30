"""Exercise the Linux socket helper with two isolated data trees and a real TLS stream."""

from contextlib import ExitStack, closing
from http.server import BaseHTTPRequestHandler, HTTPServer
import io
import ipaddress
import json
import os
from pathlib import Path
import pwd
import socket
import sqlite3
import ssl
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest.mock import patch

import migrate as m
import test_migrate
import transfer as t


class Transfer(unittest.TestCase):
    def test_credentials_require_https_and_lan(self):
        for value in ("127.0.0.1", "169.254.169.254", "8.8.8.8", "::1"):
            with self.assertRaises(ValueError):
                t.address(value)
        for url in ("http://10.0.0.2", "https://user@10.0.0.2", "https://10.0.0.2/foo"):
            with self.assertRaises(ValueError):
                t.authorize({"address": url})

    def test_digest_and_size_enforced(self):
        buf = io.BytesIO()
        sender = t.Sender(buf)
        sender.write(b"data")
        buf.write(bytes(4))
        t.send(buf, sha256="wrong")
        for n, message in [(3, "declared"), (4, "checksum")]:
            buf.seek(0)
            with self.assertRaisesRegex(ValueError, message):
                t.Receiver(buf, n, lambda size: None).verify()

    @unittest.skipUnless(sys.platform == "linux", "Linux client")
    def test_admin_key_and_session_over_https(self):
        calls = []

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def do_POST(self):
                body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                calls.append((self.path, body, self.headers.get("Authorization"),
                              self.headers.get("Cookie"), self.headers.get("X-RustyCast")))
                self.send_response(200)
                if self.path.endswith("/login"):
                    self.send_header("Set-Cookie", "rustycast_session=temporary; HttpOnly")
                self.end_headers()
                self.wfile.write(b'{"role":"admin","phase":"offering","code":"paired"}')

        with tempfile.TemporaryDirectory() as tmp, HTTPServer(("127.0.0.1", 0), Handler) as api:
            cert, key = Path(tmp) / "cert", Path(tmp) / "key"
            subprocess.run(["/usr/bin/openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt",
                            "ec_paramgen_curve:prime256v1", "-nodes", "-days", "1", "-subj",
                            "/CN=localhost", "-addext", "subjectAltName=IP:127.0.0.1",
                            "-keyout", key, "-out", cert], check=True, stderr=subprocess.DEVNULL)
            context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            context.load_cert_chain(cert, key)
            api.socket = context.wrap_socket(api.socket, server_side=True)
            thread = threading.Thread(target=api.serve_forever)
            thread.start()
            try:
                with patch.dict(os.environ, SSL_CERT_FILE=str(cert)), \
                        patch.object(t, "LAN", [ipaddress.ip_network("127.0.0.0/8")]):
                    for method in ("key", "password"):
                        request = {"method": method, "name": "admin", "credential": "example",
                                   "address": f"https://127.0.0.1:{api.server_port}"}
                        self.assertEqual(t.authorize(request), ("127.0.0.1", "paired"))
            finally:
                api.shutdown()
                thread.join()
        self.assertEqual(calls, [
            ("/api/v1/migration", {"action": "offer"}, "Bearer example", None, "1"),
            ("/api/v1/login", {"name": "admin", "password": "example"}, None, None, "1"),
            ("/api/v1/migration", {"action": "offer"}, None, "rustycast_session=temporary", "1"),
            ("/api/v1/logout", {}, None, "rustycast_session=temporary", "1"),
        ])

    def setup_pair(self):
        fixture = test_migrate.Migration()
        self.addCleanup(fixture.doCleanups)
        fixture.setUp()
        fixture.db.close()
        self.source = fixture.data
        self.vm = fixture.root / "vm"
        self.vm.mkdir()
        (self.vm / m.DB).write_bytes(b"original")
        (self.vm / m.CONFIG).write_text('listen = "0.0.0.0:9555"')
        (fixture.media / "large").write_bytes(os.urandom(3 * t.BLOCK))
        self.user = pwd.getpwnam("nobody") if os.geteuid() == 0 else fixture.user
        if os.geteuid() == 0:
            fixture.root.chmod(0o711)
            for path in fixture.root.rglob("*"):
                os.chown(path, self.user.pw_uid, self.user.pw_gid)
        else:
            self.enterContext(patch.object(os, "initgroups", lambda *a: None))
        self.enterContext(patch.object(pwd, "getpwnam", lambda name: self.user))
        self.enterContext(patch.object(m, "environment", lambda: {}))
        self.enterContext(patch.object(t, "LAN", [ipaddress.ip_network("127.0.0.0/8")]))
        with socket.create_server(("127.0.0.1", 0)) as listener:
            port = listener.getsockname()[1]
        self.enterContext(patch.multiple(t, PORT=port, TTL=8))
        self.actions = fixture.actions
        self.status = fixture.root / "status.json"
        self.sync_actions = []
        self.enterContext(patch.multiple(t, STATUS=self.status, LOCK=fixture.root / "lock",
                                         PAIR=fixture.root / "vm-pair.json",
                                         sync_service=self.sync_actions.append))
        self.connect_source()

    def connect_source(self, after_live=None):
        m.DATA = self.source
        backup = self.source.parent / "source-actions"
        backup.unlink(missing_ok=True)
        reader, writer = socket.socketpair()
        pid = os.fork()
        if pid == 0:
            reader.close()
            try:
                t.STATUS = self.source.parent / "export-status.json"
                t.PAIR = self.source.parent / "source-pair.json"
                m.service = self.actions.append
                if after_live:
                    original = t.send_live
                    def send_and_edit(wire, files):
                        original(wire, files)
                        after_live()
                    t.send_live = send_and_edit
                with writer.makefile("rwb") as out:
                    t.job(m, {"action": "offer"}, lambda **result: t.send(out, **result))
            except ValueError as error:
                if str(error) not in ("Incomplete migration response", "SSLEOFError", "BrokenPipeError"):
                    print("Source:", error, file=sys.stderr)
            finally:
                backup.write_text(json.dumps(self.actions))
                os._exit(0)
        writer.close()
        self.addCleanup(os.waitpid, pid, 0)
        with reader, reader.makefile("rwb") as src:
            self.code = t.receive(src)["code"]
        m.DATA = self.vm
        preview = {}
        t.job(m, {"action": "probe", "method": "code", "address": "127.0.0.1",
                  "credential": self.code}, preview.update)
        self.assertEqual(preview["phase"], "preview")
        self.assertGreater(preview["total"], 3 * t.BLOCK)
        self.assertFalse(self.actions)
        self.request = {"action": "activate", "address": preview["address"], "code": preview["code"],
                        "replace": True}
        self.backup = backup

    @unittest.skipUnless(sys.platform == "linux", "Linux socket supervisor")
    def test_panel_transfer(self):
        self.setup_pair()
        with self.assertRaisesRegex(ValueError, "Confirm"):
            t.job(m, self.request | {"replace": False}, lambda **r: None)
        with self.assertRaisesRegex(ValueError, "certificate"):
            t.job(m, self.request | {"code": "0" * 64 + self.code[64:]}, lambda **r: None)
        self.assertFalse(self.actions)
        t.job(m, self.request, lambda **r: None)
        self.assert_source_actions([])
        self.assertEqual(self.actions, ["stop", "start"])
        result = json.loads(self.status.read_text())
        self.assertEqual(result["phase"], "complete")
        old = self.vm.parent / (m.PREFIX + result["rollback"]) / "data"
        self.assertEqual((old / m.DB).read_bytes(), b"original")
        self.assertEqual((self.vm / "media/large").read_bytes(), (self.source / "media/large").read_bytes())
        self.assertEqual(m.config(self.vm)["listen"], "0.0.0.0:9555")
        self.assertEqual(m.inventory(self.vm / m.DB, self.vm / "media")["station_dsp_schedule"], 1)

    def pair_for_sync(self):
        self.setup_pair()
        t.job(m, self.request | {"action": "prepare", "minutes": 15}, lambda **r: None)
        self.assert_source_actions([])
        self.assertEqual(self.sync_actions, ["start"])
        pair = t.pairing()
        self.assertEqual(pair["minutes"], 15)
        self.assertEqual(pair["next_sync"] - pair["last_sync"], 900)
        self.assertNotEqual(self.code, pair["code"])
        self.assertNotIn(pair["code"], json.dumps(t.public_status({})))
        self.assertEqual(t.PAIR.stat().st_mode & 0o777, 0o600)
        self.grant = self.source.parent / "source-pair.json"
        self.assertNotIn(self.code.split(".")[1], self.grant.read_text())

    def start_listener(self):
        # A separate process group simulates the source unit after a reboot.
        pid = os.fork()
        if pid == 0:
            os.setsid()
            m.DATA = self.source
            t.PAIR = self.grant
            try:
                if os.geteuid() == 0:
                    t.sync_daemon(m)
                else:
                    t.supervise(m, {"action": "listen", "pair": t.pairing()}, self.user,
                                {}, None, None)
            finally:
                os._exit(0)

        def stop():
            try:
                os.killpg(pid, 15)
            except ProcessLookupError:
                pass
            os.waitpid(pid, 0)

        self.addCleanup(stop)
        for _ in range(100):
            try:
                with socket.create_connection(("127.0.0.1", t.PORT), timeout=.5):
                    return
            except OSError:
                time.sleep(.02)
        self.fail("source refresh listener did not start")

    @unittest.skipUnless(sys.platform == "linux", "Linux socket supervisor")
    def test_scheduled_copy_pause_resume_revoke_and_no_cutover(self):
        self.pair_for_sync()
        self.start_listener()
        pair = t.pairing()
        # A leaked read-only token cannot start a cutover.
        with self.assertRaises(ValueError):
            t.job(m, self.request | {"code": pair["code"]}, lambda **r: None)
        self.assertFalse(self.actions)
        old = (t.cache_dir(m) / "index.json").read_bytes()
        new = self.source / "media/new"
        new.write_bytes(b"auto")
        new.chmod(0o644)
        t.tick(m)
        self.assertEqual(old, (t.cache_dir(m) / "index.json").read_bytes())
        with self.assertRaises(ValueError):
            t.job(m, {"action": "schedule", "minutes": 1}, lambda **r: None)
        t.job(m, {"action": "schedule", "minutes": 0}, lambda **r: None)
        self.assertIsNone(t.pairing()["next_sync"])
        t.tick(m)
        self.assertEqual(old, (t.cache_dir(m) / "index.json").read_bytes())
        t.job(m, {"action": "schedule", "minutes": 5}, lambda **r: None)
        self.assertEqual(t.pairing()["minutes"], 5)
        t.store_pair(t.pairing() | {"next_sync": 1})
        with t.LOCK.open("a") as lock:
            t.fcntl.flock(lock, t.fcntl.LOCK_EX)
            t.tick(m)
            self.assertEqual(t.pairing()["next_sync"], 1)
        t.tick(m)
        self.assertNotIn("sync_error", t.pairing())
        self.assertGreater(t.pairing()["next_sync"], time.time())
        self.assertNotEqual(old, (t.cache_dir(m) / "index.json").read_bytes())
        self.assertTrue(any(p.read_bytes() == b"auto" for p in t.cache_dir(m).iterdir()))
        new.unlink()
        t.job(m, {"action": "refresh"}, lambda **r: None)
        self.assertFalse(any(p.read_bytes() == b"auto" for p in t.cache_dir(m).iterdir()))
        t.job(m, {"action": "unpair"}, lambda **r: None)
        for _ in range(100):
            if not self.grant.exists():
                break
            time.sleep(.01)
        self.assertFalse(self.grant.exists())
        self.assertIsNone(t.pairing())
        self.assertTrue(t.cache_dir(m).exists())
        self.assertFalse(self.actions)
        self.assertEqual((self.vm / m.DB).read_bytes(), b"original")

    @unittest.skipUnless(sys.platform == "linux", "Linux socket supervisor")
    def test_activate_prepared_without_code_keeps_source_live(self):
        self.pair_for_sync()
        self.start_listener()
        cache = t.cache_dir(m)
        large, = [f for f in cache.iterdir() if f.stat().st_size == 3 * t.BLOCK]
        inode = large.stat().st_ino
        req = dict(action="activate_prepared", address="127.0.0.1", replace=True)
        for invalid in [dict(replace=False), dict(address="127.0.0.2")]:
            with self.assertRaises(ValueError):
                t.job(m, req | invalid, lambda **r: None)
        self.assertFalse(self.actions)
        pcm = {"enabled": True, "port": 4953, "allow": ["10.5.0.8"]}
        with closing(sqlite3.connect(self.source / m.DB)) as db:
            db.execute("UPDATE station SET name='On air', access=?", (json.dumps({"pcm": pcm}),))
            db.commit()
        (self.source / "media/latest").write_bytes(b"late")
        (self.source / "media/latest").chmod(0o644)
        t.job(m, {"action": "schedule", "minutes": 0}, lambda **r: None)
        with (self.source / "lock").open("a") as lock:
            t.fcntl.flock(lock, t.fcntl.LOCK_EX)
            t.job(m, req, lambda **r: None)
        self.assertEqual(self.actions, ["stop", "start"])
        self.assertEqual((self.vm / "media/latest").read_bytes(), b"late")
        self.assertEqual((self.vm / "media/large").stat().st_ino, inode)
        with closing(sqlite3.connect(self.vm / m.DB)) as db:
            self.assertEqual(db.execute("SELECT name FROM station").fetchone(), ("On air",))
            self.assertEqual(json.loads(db.execute("SELECT access FROM station").fetchone()[0])["pcm"], pcm)
        self.assertFalse(self.grant.exists())
        self.assertIsNone(t.pairing())
        self.assertFalse(cache.exists())
        self.assertEqual(json.loads(self.status.read_text())["phase"], "complete")
        with self.assertRaises(ValueError):
            t.job(m, req, lambda **r: None)

    @unittest.skipUnless(sys.platform == "linux", "Linux socket supervisor")
    def test_legacy_source_cannot_trigger_a_stop_or_stale_activation(self):
        self.pair_for_sync()
        send = t.send
        def legacy(stream, **msg):
            msg.pop("live_snapshot", None)
            send(stream, **msg)
        with patch.object(t, "send", legacy):
            self.start_listener()
        with self.assertRaisesRegex(ValueError, "Update the source"):
            t.job(m, dict(action="activate_prepared", address="127.0.0.1", replace=True), lambda **r: None)
        self.assertFalse(self.actions)
        self.assertTrue(self.grant.exists())
        self.assertEqual((self.vm / m.DB).read_bytes(), b"original")

    @unittest.skipUnless(sys.platform == "linux", "Linux socket supervisor")
    def test_prepared_activation_requires_live_authorization_and_verified_archive(self):
        self.pair_for_sync()
        req = dict(action="activate_prepared", address="127.0.0.1", replace=True)
        with self.assertRaises(ValueError):
            t.job(m, req, lambda **r: None)
        self.start_listener()
        with patch.object(m, "extract", side_effect=ValueError("broken final archive")):
            with self.assertRaisesRegex(ValueError, "broken final archive"):
                t.job(m, req, lambda **r: None)
        self.assertTrue(self.grant.exists())
        self.assertIsNotNone(t.pairing())
        self.assertFalse(self.actions)
        self.assertEqual((self.vm / m.DB).read_bytes(), b"original")
        t.job(m, {"action": "unpair"}, lambda **r: None)
        with self.assertRaises(ValueError):
            t.job(m, req, lambda **r: None)
        self.assertFalse(self.actions)

    @unittest.skipUnless(sys.platform == "linux", "Linux socket supervisor")
    def test_schedule_retries_offline_and_ends_on_handoff(self):
        self.pair_for_sync()
        t.store_pair(t.pairing() | {"next_sync": 1})
        t.tick(m)
        self.assertIn("sync_error", t.pairing())
        self.assertGreater(t.pairing()["next_sync"], time.time())
        self.assertFalse(self.actions)
        self.connect_source()
        t.job(m, self.request, lambda **r: None)
        self.assert_source_actions([])
        self.assertEqual(self.actions, ["stop", "start"])
        self.assertFalse(self.grant.exists())
        self.assertIsNone(t.pairing())
        t.tick(m)
        self.assertFalse(t.cache_dir(m).exists())

    @unittest.skipUnless(sys.platform == "linux", "Linux socket supervisor")
    def test_live_database_includes_committed_wal_and_survives_failed_refresh(self):
        self.pair_for_sync()
        self.start_listener()
        cached = t.cache_dir(m) / m.DB
        self.assertEqual(cached.stat().st_mode & 0o777, 0o600)
        self.assertEqual(m.inventory(cached)["playlist_windows"], 2)
        writer = sqlite3.connect(self.source / m.DB)
        self.addCleanup(writer.close)
        writer.execute("PRAGMA journal_mode=WAL")
        writer.execute("PRAGMA wal_autocheckpoint=0")
        writer.execute("UPDATE station SET name='Night FM', settings=?",
                       (json.dumps({"dsp_schedule": [{}, {}]}),))
        writer.execute("INSERT INTO setting VALUES ('station_tag', '42')")
        writer.execute("UPDATE playlist SET settings=?", (json.dumps({"windows": [{}]}),))
        writer.commit()
        for suffix in ("-wal", "-shm"):
            sidecar = self.source / (m.DB + suffix)
            self.assertGreater(sidecar.stat().st_size, 0)
            if os.geteuid() == 0:
                os.chown(sidecar, self.user.pw_uid, self.user.pw_gid)
        writer.execute("UPDATE station SET name='Uncommitted'")
        t.store_pair(t.pairing() | {"next_sync": 1})
        t.tick(m)
        self.assertNotIn("sync_error", t.pairing())
        self.assertEqual(m.inventory(cached)["station_dsp_schedule"], 2)
        self.assertEqual(m.inventory(cached)["playlist_windows"], 1)
        with closing(sqlite3.connect(cached.as_uri() + "?immutable=1", uri=True)) as db:
            self.assertEqual(db.execute("SELECT name FROM station").fetchone(), ("Night FM",))
            self.assertEqual(db.execute("SELECT value FROM setting WHERE key='station_tag'").fetchone(), ("42",))
        writer.rollback()
        self.assertFalse(Path(str(cached) + "-wal").exists())
        good = cached.read_bytes()
        previous = t.pairing()["last_sync"]
        writer.execute("UPDATE station SET name='Morning FM'")
        writer.commit()
        with patch.object(m, "inventory", side_effect=ValueError("Bad snapshot")):
            t.job(m, {"action": "refresh"}, lambda **r: None)
        self.assertEqual(t.pairing()["sync_error"], "Bad snapshot")
        self.assertEqual(t.pairing()["last_sync"], previous)
        self.assertEqual(cached.read_bytes(), good)
        t.job(m, {"action": "refresh"}, lambda **r: None)
        self.assertNotIn("sync_error", t.pairing())
        with closing(sqlite3.connect(cached.as_uri() + "?immutable=1", uri=True)) as db:
            self.assertEqual(db.execute("SELECT name FROM station").fetchone(), ("Morning FM",))
        self.assertFalse(self.actions)
        self.assertEqual((self.vm / m.DB).read_bytes(), b"original")
        t.job(m, {"action": "discard"}, lambda **r: None)
        self.assertFalse(cached.exists())

    def test_database_reuses_equal_blocks_and_handles_resize(self):
        with tempfile.TemporaryDirectory() as tmp:
            old, new, target = (Path(tmp) / name for name in ("old", "new", "target"))
            data = os.urandom((t.DB_BATCH + 2) * t.DB_BLOCK + 57)
            old.write_bytes(data + b"truncated")
            edited = bytes([data[0] ^ 1]) + data[1:]
            new.write_bytes(edited)
            with ExitStack() as stack:
                left, right = socket.socketpair()
                stack.enter_context(left)
                stack.enter_context(right)
                left.settimeout(5)
                right.settimeout(5)
                src = stack.enter_context(left.makefile("rwb"))
                dst = stack.enter_context(right.makefile("rwb"))
                out = io.BytesIO()
                requests = []
                original = t.send

                def record(stream, **message):
                    if "need" in message:
                        requests.extend(message["need"])
                    original(stream, **message)

                with patch.object(t, "send", record):
                    thread = threading.Thread(target=t.send_database, args=(src, new))
                    thread.start()
                    t.receive_database(dst, old, target, out)
                    thread.join()
            self.assertEqual(target.read_bytes(), edited)
            self.assertEqual(len(requests), t.DB_BATCH + 3)
            self.assertEqual(sum(requests), 1)
            self.assertEqual(old.read_bytes(), data + b"truncated")

    def test_database_rejects_bad_digest(self):
        with tempfile.TemporaryDirectory() as tmp:
            wire = io.BytesIO()
            t.send(wire, database_bytes=3)
            t.send(wire, hashes=["x"])
            wire.write(b"abc")
            t.send(wire, sha256="wrong")
            wire.seek(0)
            with patch.object(t, "send"), self.assertRaisesRegex(ValueError, "checksum mismatch"):
                t.receive_database(wire, Path(tmp) / "missing", Path(tmp) / "stage", io.BytesIO())

    def assert_source_actions(self, expected):
        for _ in range(100):
            if self.backup.exists() and self.backup.stat().st_size:
                break
            time.sleep(.05)
        self.assertEqual(json.loads(self.backup.read_text()), expected)

    @unittest.skipUnless(sys.platform == "linux", "Linux socket supervisor")
    def test_interrupted_live_copy_never_stops_source(self):
        self.setup_pair()
        with patch.object(t.Receiver, "verify", side_effect=ValueError("broken stream")):
            with self.assertRaisesRegex(ValueError, "broken stream"):
                t.job(m, self.request, lambda **r: None)
        self.assert_source_actions([])
        self.assertFalse(self.actions)
        self.assertEqual((self.vm / m.DB).read_bytes(), b"original")

    @unittest.skipUnless(sys.platform == "linux", "Linux socket supervisor")
    def test_final_failure_leaves_both_services_running(self):
        self.setup_pair()
        with patch.object(m, "extract", side_effect=ValueError("broken final archive")):
            with self.assertRaisesRegex(ValueError, "broken final archive"):
                t.job(m, self.request, lambda **r: None)
        self.assert_source_actions([])
        self.assertFalse(self.actions)
        self.assertEqual((self.vm / m.DB).read_bytes(), b"original")
        self.assertFalse(list(self.vm.parent.glob(m.PREFIX + "*")))


    @unittest.skipUnless(sys.platform == "linux", "Linux socket supervisor")
    def test_manual_preparation_and_last_minute_changes(self):
        self.setup_pair()
        # Cover multiple batches and zero-length files.
        for n in range(70):
            path = self.source / "media" / f"file{n}"
            path.touch()
            path.chmod(0o644)
        t.job(m, self.request | {"action": "prepare", "replace": False}, lambda **r: None)
        self.assert_source_actions([])
        self.assertFalse(self.actions)
        self.assertEqual(json.loads(self.status.read_text())["phase"], "prepared")
        self.assertEqual((self.vm / m.DB).read_bytes(), b"original")
        cache = t.cache_dir(m)
        large, = [f for f in cache.iterdir() if f.stat().st_size == 3 * t.BLOCK]
        inode = large.stat().st_ino
        (self.source / "media/file1").unlink()
        (self.source / "media/file2").write_bytes(b"between")
        # The fixture parent is root in container tests. Allow the worker to read the change.
        (self.source / "media/file2").chmod(0o644)

        def final_edits():
            media = self.source / "media"
            (media / "file3").unlink()
            (media / "file4").rename(media / "renamed")
            song = media / "Los años.mp3"
            old = song.stat()
            song.write_bytes(b"other")
            os.utime(song, ns=(old.st_atime_ns, old.st_mtime_ns))
            (media / "new").write_bytes(b"latest")
            (media / "new").chmod(0o644)
            db = sqlite3.connect(self.source / m.DB)
            db.execute("UPDATE station SET name = 'Last minute'")
            db.commit()
            db.close()

        self.connect_source(final_edits)
        t.job(m, self.request, lambda **r: None)
        self.assert_source_actions([])
        self.assertEqual(self.actions, ["stop", "start"])
        self.assertFalse(cache.exists())
        media = self.vm / "media"
        self.assertEqual((media / "large").stat().st_ino, inode)
        self.assertEqual((media / "Los años.mp3").read_bytes(), b"other")
        self.assertEqual((media / "new").read_bytes(), b"latest")
        self.assertEqual((media / "file2").read_bytes(), b"between")
        self.assertTrue((media / "renamed").exists())
        self.assertFalse(any((media / f"file{n}").exists() for n in [1, 3, 4]))
        db = sqlite3.connect(self.vm / m.DB)
        self.assertEqual(db.execute("SELECT name FROM station").fetchone(), ("Last minute",))
        db.close()

    @unittest.skipUnless(sys.platform == "linux", "Linux socket supervisor")
    def test_discard_only_removes_prepared_copy(self):
        self.setup_pair()
        t.job(m, self.request | {"action": "prepare"}, lambda **r: None)
        self.assert_source_actions([])
        t.job(m, {"action": "discard"}, lambda **r: None)
        self.assertFalse(t.cache_dir(m).exists())
        self.assertFalse(self.actions)
        self.assertEqual((self.vm / m.DB).read_bytes(), b"original")


if __name__ == "__main__":
    unittest.main()

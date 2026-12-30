"""Exercise the Linux socket helper with two isolated data trees and a real TLS stream."""

from http.server import BaseHTTPRequestHandler, HTTPServer
import io
import ipaddress
import json
import os
from pathlib import Path
import pwd
import socket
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
        self.enterContext(patch.object(t, "STATUS", self.status))
        backup = fixture.root / "source-actions"
        reader, writer = socket.socketpair()
        pid = os.fork()
        if pid == 0:
            reader.close()
            try:
                t.STATUS = fixture.root / "export-status.json"
                with writer.makefile("rwb") as out:
                    t.job(m, {"action": "offer"}, lambda **result: t.send(out, **result))
            except ValueError as error:
                if str(error) != "Incomplete migration response":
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
        self.request = {"action": "pull", "address": preview["address"], "code": preview["code"],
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
        self.assert_source_actions(["stop"])
        self.assertEqual(self.actions, ["stop", "start"])
        result = json.loads(self.status.read_text())
        self.assertEqual(result["phase"], "complete")
        old = self.vm.parent / (m.PREFIX + result["rollback"]) / "data"
        self.assertEqual((old / m.DB).read_bytes(), b"original")
        self.assertEqual((self.vm / "media/large").read_bytes(), (self.source / "media/large").read_bytes())
        self.assertEqual(m.config(self.vm)["listen"], "0.0.0.0:9555")
        self.assertEqual(m.inventory(self.vm / m.DB, self.vm / "media")["station_dsp_schedule"], 1)

    def assert_source_actions(self, expected):
        for _ in range(100):
            if self.backup.exists() and self.backup.stat().st_size:
                break
            time.sleep(.05)
        self.assertEqual(json.loads(self.backup.read_text()), expected)

    @unittest.skipUnless(sys.platform == "linux", "Linux socket supervisor")
    def test_interrupted_transfer_restores_source(self):
        self.setup_pair()
        with patch.object(t.Receiver, "verify", side_effect=ValueError("broken stream")):
            with self.assertRaisesRegex(ValueError, "broken stream"):
                t.job(m, self.request, lambda **r: None)
        self.assert_source_actions(["stop", "start"])
        self.assertFalse(self.actions)
        self.assertEqual((self.vm / m.DB).read_bytes(), b"original")
        self.assertFalse(list(self.vm.parent.glob(m.PREFIX + "*")))


if __name__ == "__main__":
    unittest.main()

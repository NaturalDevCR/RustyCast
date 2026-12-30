"""Run with python3 -B deploy/linux/test_migrate.py. No live services or guests."""

import contextlib
import hashlib
import io
import json
import os
import pwd
import sqlite3
import sys
import tarfile
import tempfile
import unittest
from argparse import Namespace
from pathlib import Path
from unittest.mock import patch

import migrate as m


SCHEMA = Path(__file__).resolve().parents[2] / "crates/rustycast-store/src/schema.sql"


class Migration(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.data = self.root / "rustycast"
        self.user = pwd.getpwuid(os.geteuid())
        self.archive = self.root / "radio.tar"
        self.media = self.data / "media"
        self.media.mkdir(parents=True)
        self.song = "Los años.mp3"
        (self.media / self.song).write_bytes(b"music")
        (self.data / "modules").mkdir()
        (self.data / "modules/cookies").write_bytes(b"secret")
        (self.data / "modules/tool").touch(mode=0o755)
        (self.data / "recordings").mkdir()
        (self.data / "recordings/input.wav").write_bytes(b"recording")
        (self.data / "config.toml").write_text("mdns = false\n")
        (self.data / "backups").mkdir()
        (self.data / "backups/old.db").write_bytes(b"backup")

        self.db = sqlite3.connect(self.data / m.DB)
        self.addCleanup(self.db.close)
        self.db.executescript(SCHEMA.read_text())
        self.db.create_function("guest_device", 1, lambda value: value)
        version = 1
        while (migration := SCHEMA.with_name(f"v{version + 1}.sql")).exists():
            self.db.executescript(migration.read_text())
            version += 1
        self.db.execute(f"PRAGMA user_version={version}")
        self.db.executescript("""
            PRAGMA journal_mode=WAL;
            INSERT INTO setting VALUES ('server_id','"radio"');
            INSERT INTO station(slug,name,settings,dsp,access,planner,created_at)
                VALUES ('fm','FM','{"dsp_schedule":[{}]}','{"eq":{"bands":[{"gain_db":-7}]}}','{}','{}',1);
            INSERT INTO playlist(station,name,settings) VALUES (1,'Morning','{"windows":[{},{}]}');
            INSERT INTO clockwheel(station,name,settings) VALUES (1,'Day','{"windows":[{}]}');
            INSERT INTO user(name,password,role,stations,created_at) VALUES ('me','hash','admin','null',0);
        """)
        self.db.execute("INSERT INTO track(path,folder,size,mtime,title,added_at) VALUES (?,'',5,0,'Hit',0)",
                        (self.song,))
        self.db.execute("INSERT INTO deep_queue(track,identity) VALUES (1,X'CAFE')")
        self.db.commit()
        self.assertGreater((self.data / (m.DB + "-wal")).stat().st_size, 0)
        old_umask = os.umask(0o077)
        self.addCleanup(os.umask, old_umask)
        self.actions = []
        self.mounts = self.root / "mountinfo"
        self.mounts.touch()
        self.enterContext(patch.multiple(
            m, DATA=self.data, ROOT_UID=os.geteuid(), MOUNTS=self.mounts,
            service=self.actions.append, systemd=lambda prop: "active", log=lambda message: None,
            as_owner=lambda user: contextlib.nullcontext(), healthy=lambda: None,
        ))
        if sys.platform != "linux":
            def swap(previous):
                tmp = self.root / "temp"
                self.data.rename(tmp)
                previous.rename(self.data)
                tmp.rename(previous)
            self.enterContext(patch.object(m, "exchange", swap))
        self.args = Namespace(command="import", archive=str(self.archive), sha256=None, listen=None,
                              dry_run=False, replace=True, external_media=None)

    def prepare(self, changes=None):
        m.export(self.args, self.user, changes or {})
        self.db.close()
        self.assertEqual(self.actions, ["stop"])
        self.actions.clear()
        self.args.sha256 = hashlib.sha256(self.archive.read_bytes()).hexdigest()
        self.data.rename(self.root / "source")
        self.data.mkdir()
        (self.data / m.DB).write_bytes(b"destination")

    def test_roundtrip_and_rollback(self):
        self.prepare()
        self.assertEqual(self.archive.stat().st_mode & 0o777, 0o600)
        self.args.dry_run = True
        m.restore(self.args, self.user)
        self.assertFalse(self.actions)
        self.args.dry_run = False
        m.restore(self.args, self.user)
        self.assertEqual(self.actions, ["stop", "start"])
        counts = m.inventory(self.data / m.DB, self.media)
        self.assertEqual(counts["station"], 1)
        with contextlib.closing(sqlite3.connect(self.data / m.DB)) as db:
            dsp = json.loads(db.execute("SELECT dsp FROM station").fetchone()[0])
            self.assertEqual(dsp["eq"]["bands"][0]["gain_db"], -7)
            self.assertEqual(db.execute("SELECT track FROM deep_queue").fetchone(), (1,))
        self.assertEqual(counts["playlist_windows"], 2)
        self.assertEqual(counts["clockwheel_windows"], 1)
        self.assertEqual(counts["station_dsp_schedule"], 1)
        self.assertEqual(counts["user"], 1)
        self.assertEqual((self.media / self.song).read_bytes(), b"music")
        self.assertEqual((self.data / "modules/cookies").read_bytes(), b"secret")
        self.assertEqual((self.data / "modules/cookies").stat().st_mode & 0o777, 0o600)
        self.assertTrue(os.access(self.data / "modules/tool", os.X_OK))
        self.assertEqual((self.data / "backups/old.db").read_bytes(), b"backup")
        self.assertEqual((self.data / "recordings/input.wav").read_bytes(), b"recording")
        self.assertEqual(m.config(self.data), {"mdns": False})
        self.assertFalse((self.data / (m.DB + "-wal")).exists())
        backup, = self.root.glob(m.PREFIX + "*")
        self.args.command = "rollback"
        self.args.id = backup.name.removeprefix(m.PREFIX)
        m.restore(self.args, self.user)
        self.assertEqual((self.data / m.DB).read_bytes(), b"destination")
        self.assertEqual((backup / "data/media" / self.song).read_bytes(), b"music")

    def test_source_refuses_links_and_overwrite(self):
        link = self.media / "link"
        link.symlink_to(self.root)
        with self.assertRaisesRegex(ValueError, "link"):
            m.export(self.args, self.user, {})
        link.unlink()
        self.archive.write_bytes(b"existing archive")
        with self.assertRaisesRegex(ValueError, "new archive"):
            m.export(self.args, self.user, {})
        self.assertFalse(self.actions)
        self.assertEqual(self.archive.read_bytes(), b"existing archive")

    def test_external_media_and_environment(self):
        external = self.media.rename(self.root / "external music")
        self.media.mkdir()
        (self.media / "local.mp3").write_bytes(b"old")
        changes = {"media_dir": str(external), "analysis_threads": 3}
        with self.assertRaisesRegex(ValueError, "external-media"):
            m.export(self.args, self.user, changes)
        self.args.external_media = external
        self.prepare(changes)
        self.args.listen = "0.0.0.0:9000"
        m.restore(self.args, self.user)
        config = m.config(self.data)
        self.assertEqual(config["analysis_threads"], 3)
        self.assertEqual(config["listen"], "0.0.0.0:9000")
        self.assertEqual((self.data / "config.toml.original").read_text(), "mdns = false\n")
        self.assertEqual((self.media / "local.mp3").read_bytes(), b"old")
        self.assertEqual((self.data / config["media_dir"] / self.song).read_bytes(), b"music")

    def test_export_preview_and_failure_restart(self):
        self.args.dry_run = True
        m.export(self.args, self.user, {})
        self.assertFalse(self.actions)
        self.assertFalse(self.archive.exists())
        self.args.dry_run = False
        (self.media / self.song).unlink()
        with self.assertRaisesRegex(ValueError, "active track"):
            m.export(self.args, self.user, {})
        self.assertEqual(self.actions, ["stop", "start"])

    def test_invalid_database_does_not_stop_the_vm(self):
        self.prepare()
        with tarfile.open(self.archive, "r") as tar:
            members = [(entry, tar.extractfile(entry).read() if entry.isfile() else b"")
                       for entry in tar]
        with tarfile.open(self.archive, "w") as tar:
            for entry, body in members:
                if entry.name == "data/rustycast.db":
                    body = b"!" * len(body)
                tar.addfile(entry, io.BytesIO(body))
        self.args.sha256 = hashlib.sha256(self.archive.read_bytes()).hexdigest()
        with self.assertRaises(sqlite3.DatabaseError):
            m.restore(self.args, self.user)
        self.assertFalse(self.actions)
        self.assertEqual((self.data / m.DB).read_bytes(), b"destination")
        self.assertFalse(list(self.root.glob(m.PREFIX + "*")))

    def test_health_failure_restores_destination(self):
        self.prepare()
        with patch.object(m, "healthy", side_effect=[ValueError("down"), None]):
            with self.assertRaisesRegex(ValueError, "down"):
                m.restore(self.args, self.user)
        self.assertEqual(self.actions, ["stop", "start", "stop", "start"])
        self.assertEqual((self.data / m.DB).read_bytes(), b"destination")

    def test_refuse_damage_mounts_and_missing_consent(self):
        self.prepare()
        self.args.replace = False
        with self.assertRaisesRegex(ValueError, "replace"):
            m.restore(self.args, self.user)
        self.args.replace = True
        self.mounts.write_text(f"1 2 0:1 / {self.media} rw\n")
        with self.assertRaisesRegex(ValueError, "mount"):
            m.restore(self.args, self.user)
        self.mounts.write_text("")
        self.archive.write_bytes(self.archive.read_bytes()[:-100])
        with self.assertRaisesRegex(ValueError, "SHA256"):
            m.restore(self.args, self.user)
        self.assertFalse(self.actions)
        self.assertEqual((self.data / m.DB).read_bytes(), b"destination")

    def test_reject_unsafe_paths_and_links(self):
        self.prepare()
        for name in ("data/../../escape", "data/link"):
            with tarfile.open(self.archive, "w") as tar:
                raw = json.dumps({"format": 1, "machine": m.platform.machine(), "counts": {}}).encode()
                header = tarfile.TarInfo("migration.json")
                header.size = len(raw)
                tar.addfile(header, io.BytesIO(raw))
                info = tarfile.TarInfo(name)
                if name.endswith("link"):
                    info.type = tarfile.SYMTYPE
                    info.linkname = "/tmp"
                tar.addfile(info)
            self.args.sha256 = hashlib.sha256(self.archive.read_bytes()).hexdigest()
            with self.assertRaisesRegex(ValueError, "Unsafe"):
                m.restore(self.args, self.user)
        self.assertFalse(self.actions)


if __name__ == "__main__":
    unittest.main()

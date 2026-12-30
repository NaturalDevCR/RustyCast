#!/usr/bin/python3 -I
"""Move a systemd RustyCast installation between Linux guests. See docs/migration.md."""

import argparse
import ctypes
import fcntl
import hashlib
import io
import json
import os
import platform
import pwd
import re
import shlex
import shutil
import signal
import sqlite3
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
from contextlib import closing, contextmanager
from pathlib import Path

if sys.version_info < (3, 11):
    sys.exit("rustycast-migrate needs Python 3.11 or newer")
import tomllib

DATA = Path("/var/lib/rustycast")
ROOT_UID = 0
MOUNTS = Path("/proc/self/mountinfo")
BIN = "/usr/local/bin/rustycast"
DB = "rustycast.db"
CONFIG = "config.toml"
TRANSIENT = {"lock", DB + "-shm", DB + "-wal", DB + "-journal"}
SETTINGS = {"media_dir": str, "listen": str, "analysis_threads": int, "mdns": bool}
PREFIX = ".rustycast-rollback-"


def require(ok, message):
    if not ok:
        raise ValueError(message)


def log(message):
    print(message, file=sys.stderr, flush=True)


def systemd(prop):
    return subprocess.check_output(
        ["systemctl", "show", "rustycast", "--value", "-p", prop], text=True
    ).strip()


def service(action):
    log(f"systemctl {action} rustycast")
    subprocess.run(["systemctl", action, "rustycast"], check=True, stdout=sys.stderr)


def healthy():
    for _ in range(30):
        if systemd("ActiveState") == "active":
            result = subprocess.run(
                ["runuser", "-u", "rustycast", "--", "env", "-i", f"RUSTYCAST_DATA_DIR={DATA}",
                 BIN, "healthcheck"], capture_output=True
            )
            if not result.returncode:
                return
        time.sleep(1)
    raise ValueError("RustyCast healthcheck failed. See journalctl -u rustycast")


def environment():
    require(systemd("User") == "rustycast" and not systemd("EnvironmentFiles"),
            "Expected the standard rustycast.service without EnvironmentFile")
    env = dict(entry.split("=", 1) for entry in shlex.split(systemd("Environment")))
    require(env.get("RUSTYCAST_DATA_DIR") == str(DATA) and "--data-dir" not in systemd("ExecStart"),
            f"Expected the standard data folder {DATA}")
    changes = {}
    for key, kind in SETTINGS.items():
        value = env.get("RUSTYCAST_" + key.upper())
        if value:
            changes[key] = json.loads(value) if kind is bool else kind(value)
    return changes


def config(folder):
    path = folder / CONFIG
    require(not path.is_symlink(), f"Refusing symlink {path}")
    return tomllib.loads(path.read_text("utf-8")) if path.exists() else {}


def media_path(settings):
    path = DATA / settings.get("media_dir", "media")
    require(path != DATA and path.resolve() == path, "Use a real media folder without symlinks or ..")
    return path


def sources(changes, external):
    settings = config(DATA) | changes
    media = media_path(settings)
    require(media.is_dir(), f"Missing music folder {media}. Check mounts")
    roots = [(DATA, Path("."))]
    if not media.is_relative_to(DATA):
        require(external == media and not DATA.is_relative_to(media),
                f"Verify the external library, then pass --external-media {shlex.quote(str(media))}")
        # Keep any old local library too. Track paths are relative to the active library.
        name = "media"
        while (DATA / name).exists():
            name += "-import"
        roots.append((media, Path(name)))
        changes["media_dir"] = name
    else:
        require(external is None, f"The configured media folder is {media}")
    log(f"Music: {media} -> {media_path(settings | changes)}")
    return roots


def entries(folder, prefix, live=False):
    try:
        items = list(folder.iterdir()) if live else folder.iterdir()
    except FileNotFoundError:
        if live:
            return
        raise
    for item in items:
        rel = prefix / item.name
        try:
            mode = item.lstat().st_mode
        except FileNotFoundError:
            if live:
                continue
            raise
        require(stat.S_ISREG(mode) or stat.S_ISDIR(mode), f"Unsupported link or special file: {item}")
        if str(rel) in TRANSIENT or str(rel) == DB:
            continue
        yield item, rel
        if stat.S_ISDIR(mode):
            yield from entries(item, rel, live)


def files(roots, live=False):
    for folder, prefix in roots:
        if prefix != Path("."):
            yield folder, prefix
        yield from entries(folder, prefix, live)


def inventory(database, media=None):
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro&immutable=1", uri=True)) as db:
        require(db.execute("PRAGMA integrity_check").fetchone() == ("ok",),
                "SQLite integrity check failed")
        counts = {"schema": db.execute("PRAGMA user_version").fetchone()[0]}
        require(counts["schema"] > 0, "Missing RustyCast schema")
        for table in ("station", "track", "setting", "playlist", "clockwheel", "user", "history"):
            counts[table] = db.execute(f"SELECT count(*) FROM {table}").fetchone()[0]
        counts["planners"] = db.execute("SELECT count(planner) FROM station").fetchone()[0]
        for table, key in (("station", "dsp_schedule"), ("playlist", "windows"), ("clockwheel", "windows")):
            counts[table + "_" + key] = sum(len(json.loads(value).get(key, []))
                                              for value, in db.execute(f"SELECT settings FROM {table}"))
        # Validate active paths when assembling the full archive, not a database-only refresh.
        if media is None:
            return counts
        tracks = db.execute("SELECT path FROM track WHERE trashed_at IS NULL AND missing_since IS NULL")
        for (name,) in tracks:
            require(not Path(name).is_absolute() and ".." not in Path(name).parts
                    and (media / name).is_file(), f"Missing or invalid active track: {name!r}")
        log("SQLite: " + ", ".join(f"{k}={v}" for k, v in counts.items()))
        return counts


@contextmanager
def as_owner(user):
    # Read only files the service can access, including in bind mounts of unprivileged LXCs.
    gid, groups = os.getegid(), os.getgroups()
    try:
        os.initgroups(user.pw_name, user.pw_gid)
        os.setegid(user.pw_gid)
        os.seteuid(user.pw_uid)
        yield
    finally:
        os.seteuid(0)
        os.setegid(gid)
        os.setgroups(groups)


class Writer:
    def __init__(self, stream):
        self.stream = stream
        self.hash = hashlib.sha256()

    def write(self, block):
        self.hash.update(block)
        self.stream.write(block)


def snapshot_database(snapshot):
    # Hold a single SQLite read view during backup only. Committed WAL changes are
    # included, and the read transaction ends before any network transfer.
    path = DATA / DB
    require(not path.is_symlink() and path.is_file(), "Invalid database path")
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as src, \
            closing(sqlite3.connect(snapshot)) as dst:
        src.execute("BEGIN")
        src.execute("SELECT value FROM setting WHERE key='server_id'").fetchone()
        src.backup(dst, pages=256)
        src.rollback()
        dst.execute("PRAGMA journal_mode=DELETE")


def pack(output, roots, changes, snapshot, reference=None, send_db=None):
    snapshot_database(snapshot)
    media = roots[-1][0] if len(roots) > 1 else media_path(config(DATA) | changes)
    meta = {"format": 1, "machine": platform.machine(), "changes": changes,
            "counts": inventory(snapshot, media)}
    # Panel transfers synchronize SQLite separately. CLI archives remain self-contained.
    if send_db:
        send_db(snapshot)
    raw = json.dumps(meta).encode()
    writer = Writer(output)
    with tarfile.open(fileobj=writer, mode="w|", dereference=True,
                      bufsize=1024**2, copybufsize=1024**2) as tar:
        info = tarfile.TarInfo("migration.json")
        info.size = len(raw)
        tar.addfile(info, io.BytesIO(raw))
        if not send_db:
            tar.add(snapshot, "data/" + DB)
        for path, rel in files(roots):
            before = path.stat()
            key = reference(rel, before) if reference else None
            if key:
                info = tar.gettarinfo(path, f"data/{rel}")
                info.size = 0
                info.pax_headers["rustycast.cached"] = key
                tar.addfile(info)
            else:
                tar.add(path, f"data/{rel}", recursive=False)
            after = path.stat()
            require((before.st_size, before.st_mtime_ns, before.st_ctime_ns, before.st_ino)
                    == (after.st_size, after.st_mtime_ns, after.st_ctime_ns, after.st_ino),
                    f"File changed during export: {path}")
    output.flush()
    return writer.hash.hexdigest()


def export(args, user, changes):
    changes = changes.copy()
    roots = sources(changes, args.external_media)
    require((DATA / DB).is_file() and not (DATA / DB).is_symlink(), "Missing or unsafe database")
    if args.archive != "-":
        path = Path(args.archive)
        require(not path.exists() and not path.is_symlink(), "Choose a new archive name")
        require(not any(path.resolve().is_relative_to(root) for root, _ in roots),
                "Save the archive outside the source folders")
    elif not args.dry_run:
        require(not sys.stdout.isatty(), "Redirect binary output to a private file")
    with as_owner(user):
        count = size = 0
        for item, _ in files(roots):
            if item.is_file():
                if os.access in os.supports_effective_ids:
                    require(os.access(item, os.R_OK, effective_ids=True), f"Cannot read {item}")
                count += 1
                size += item.stat().st_size
    log(f"{count} files plus SQLite, about {size + (DATA / DB).stat().st_size:,} bytes before tar overhead")
    if args.dry_run:
        return
    active = systemd("ActiveState") == "active"
    try:
        service("stop")
        with tempfile.TemporaryDirectory(dir=DATA.parent) as tmp:
            os.chown(tmp, user.pw_uid, user.pw_gid)
            output = sys.stdout.buffer if args.archive == "-" else path.open("xb")
            try:
                with as_owner(user), (DATA / "lock").open("a") as lock:
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    digest = pack(output, roots, changes, Path(tmp) / DB)
                if args.archive != "-":
                    os.fsync(output.fileno())
            finally:
                if args.archive != "-":
                    output.close()
    except BaseException:
        if active:
            service("start")
        raise
    log(f"SHA256: {digest}")
    log("Source left stopped. Keep it off until cutover or start it again to cancel the move.")


def unpack(args, stage, user):
    path = Path(args.archive)
    require(path.is_file() and not path.is_symlink() and not path.resolve().is_relative_to(DATA),
            "Use a regular archive outside the destination")
    require(path.stat().st_uid == ROOT_UID and not path.stat().st_mode & 0o077,
            "Use a root-owned archive with chmod 600")
    require(path.stat().st_size < shutil.disk_usage(DATA.parent).free,
            "Insufficient space in /var/lib for staging")
    with path.open("rb") as source:
        digest = hashlib.file_digest(source, "sha256").hexdigest()
        require(digest == args.sha256.lower(), "SHA256 mismatch. Check the original export")
        source.seek(0)
        extract(source, stage, user, args.listen)


def extract(source, stage, user, listen, limit=None, reuse=None, synced_db=False):
    with tarfile.open(fileobj=source, mode="r|", bufsize=1024**2) as tar:
        header = tar.next()
        require(header and header.name == "migration.json" and header.isfile()
                and header.size <= 65536, "Missing migration manifest")
        meta = json.load(tar.extractfile(header))
        require(meta["format"] == 1 and meta["machine"] == platform.machine(),
                "Unsupported archive format or different CPU architecture")
        log(f"Exported SQLite counts: {meta['counts']}")
        seen = {Path(DB)} if synced_db else set()
        size = 0
        while (entry := tar.next()) is not None:
            rel = Path(entry.name).relative_to("data")
            require(rel.parts and ".." not in rel.parts and str(rel) not in TRANSIENT
                    and rel not in seen and (entry.isdir() or entry.isreg())
                    and not entry.issparse(), f"Unsafe archive entry: {entry.name!r}")
            seen.add(rel)
            size += entry.size
            require(entry.size >= 0 and (limit is None or size <= limit), "Unexpected archive size")
            if "rustycast.cached" in entry.pax_headers:
                require(reuse and stage and entry.isreg() and entry.size == 0 and str(rel) != DB,
                        "Unexpected cached file")
                reuse(entry.pax_headers["rustycast.cached"], stage / rel)
                continue
            if stage is None:
                continue
            target = stage / rel
            if entry.isdir():
                target.mkdir()
            else:
                with target.open("xb") as out:
                    shutil.copyfileobj(tar.extractfile(entry), out, 1024**2)
                target.chmod(0o700 if entry.mode & 0o111 else 0o600)
                os.utime(target, (entry.mtime, entry.mtime))
            os.chown(target, user.pw_uid, user.pw_gid)
    require(Path(DB) in seen, "Missing database")
    log(f"Read archive, {len(seen)} entries, {size:,} bytes")
    if stage is None:
        return
    changes = meta["changes"]
    if listen:
        changes["listen"] = listen
    settings = config(stage) | changes
    if changes:
        require(all(k in SETTINGS and type(v) is SETTINGS[k] for k, v in settings.items()),
                "Unexpected config.toml setting")
        path = stage / CONFIG
        if path.exists():
            original = stage / "config.toml.original"
            while original.exists():
                original = original.with_suffix(original.suffix + ".old")
            path.rename(original)
        path.write_text("".join(f"{k} = {json.dumps(v, ensure_ascii=False)}\n"
                                for k, v in settings.items()), encoding="utf-8")
        os.chown(path, user.pw_uid, user.pw_gid)
    media = stage / media_path(settings).relative_to(DATA)
    require(media.is_dir(), "Missing imported music directory")
    require(inventory(stage / DB, media) == meta["counts"], "SQLite counts changed")
    os.chown(stage, user.pw_uid, user.pw_gid)
    stage.chmod(0o750)


def exchange(previous):
    # One Linux rename, even across a crash. The inactive tree stays behind a root-only parent.
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.renameat2(-100, os.fsencode(DATA), -100, os.fsencode(previous), 2):
        code = ctypes.get_errno()
        raise OSError(code, os.strerror(code))


def activate(previous):
    active = systemd("ActiveState") == "active"
    log(f"Rollback ID: {previous.parent.name.removeprefix(PREFIX)}")
    swapped = False
    try:
        service("stop")
        exchange(previous)
        swapped = True
        service("start")
        healthy()
    except BaseException:
        if swapped:
            log("Activation failed. Returning to the previous data.")
            service("stop")
            exchange(previous)
        if active:
            service("start")
            healthy()
        raise
    log("RustyCast is healthy. The previous installation is saved for rollback.")


def check_mounts():
    with MOUNTS.open(encoding="utf-8") as mounts:
        for line in mounts:
            mount = Path(line.split()[4])
            require(not mount.is_relative_to(DATA), f"Destination contains a mount: {mount}")


def restore(args, user):
    require(args.dry_run or args.replace, "Use --dry-run first or --replace to activate the copy")
    check_mounts()
    if args.command == "rollback":
        require(re.fullmatch("[a-z0-9_]+", args.id), "Invalid rollback ID")
        root = DATA.parent / (PREFIX + args.id)
        require(not root.is_symlink() and root.stat().st_uid == ROOT_UID and not root.stat().st_mode & 0o077,
                "Unsafe rollback directory")
        previous = root / "data"
        require(previous.is_dir() and not previous.is_symlink() and (previous / DB).is_file(),
                "Missing rollback data")
        if not args.dry_run:
            activate(previous)
    elif args.dry_run:
        unpack(args, None, user)
    else:
        root = Path(tempfile.mkdtemp(dir=DATA.parent, prefix=PREFIX))
        previous = root / "data"
        try:
            previous.mkdir()
            unpack(args, previous, user)
        except BaseException:
            shutil.rmtree(root)
            raise
        # Never delete either directory once activation begins, including on interruption.
        activate(previous)


def main():
    if sys.argv[1:] in (["--panel"], ["--sync"]):
        # Only import the root-installed companion, even if invoked from a writable directory.
        sys.path.insert(0, "/usr/local/lib/rustycast")
        import transfer
        entry = transfer.panel if sys.argv[1] == "--panel" else transfer.sync_daemon
        entry(sys.modules[__name__])
        return
    parser = argparse.ArgumentParser(description=__doc__)
    actions = parser.add_subparsers(required=True, dest="command")
    for name in ("export", "import", "rollback"):
        sub = actions.add_parser(name)
        sub.add_argument("id" if name == "rollback" else "archive",
                         help={"export": "New tar file or - for stdout", "import": "Local tar file",
                               "rollback": "ID printed during import"}[name])
        sub.add_argument("--dry-run", action="store_true", help="Check without stopping the service")
        if name == "export":
            sub.add_argument("--external-media", type=Path, help="Confirm the configured external folder")
        else:
            sub.add_argument("--replace", action="store_true", help="Swap data and start the service")
        if name == "import":
            sub.add_argument("--sha256", required=True, help="Digest from the source")
            sub.add_argument("--listen", help="Override the old bind address, e.g. 0.0.0.0:8000")
    args = parser.parse_args()
    require(os.geteuid() == 0, "Run with sudo")
    os.umask(0o077)
    require(DATA.is_dir() and DATA.resolve() == DATA, f"Expected {DATA} from the Linux installer")
    user = pwd.getpwnam("rustycast")
    with open("/run/rustycast-migrate.lock", "a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        changes = environment()
        if args.command == "export":
            export(args, user, changes)
        else:
            require(not changes, "Remove conflicting RustyCast settings from systemd overrides first")
            restore(args, user)


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    signal.signal(signal.SIGHUP, signal.default_int_handler)
    try:
        main()
    except (Exception, KeyboardInterrupt) as error:
        sys.exit(f"Migration failed: {error or 'interrupted'}")

//! Unpacks tools. Only plain files, and never outside of the target folder.

use std::fs::Permissions;
use std::fs::{File, OpenOptions, create_dir_all};
use std::io::{BufReader, ErrorKind, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use crate::ToolError;

const MAX_FILES: usize = 5000;
const MAX_SIZE: u64 = 1 << 30;
/// All of a tar, with the parts that are skipped. FFmpeg comes with more than is taken.
const MAX_TAR: u64 = 4 << 30;
/// Memory for unpacking `xz`, in KiB. FFmpeg needs a dictionary of 256 MiB and a little more.
const MAX_MEMORY: u32 = 257 << 10;

/// The reason is one line, even if it holds a name from the archive.
fn bad(e: impl std::fmt::Display) -> ToolError {
    ToolError::Archive(e.to_string().replace(char::is_control, " "))
}

/// A name that is there already, or used for a file and a folder, or too long, is the fault of the
/// archive. The rest, like a full disk, is not.
fn not_written(e: std::io::Error) -> ToolError {
    use ErrorKind as K;
    match e.kind() {
        K::AlreadyExists | K::NotADirectory | K::IsADirectory => bad(e),
        K::InvalidFilename | K::InvalidInput => bad(e),
        _ => e.into(),
    }
}

/// Writes up to `limit` bytes of an entry. Only what goes wrong while reading is the fault of the
/// archive.
fn pour(from: &mut dyn Read, to: &mut dyn Write, limit: u64) -> Result<u64, ToolError> {
    let mut from = from.take(limit);
    let mut buffer = vec![0; 64 << 10];
    let mut written = 0;
    loop {
        match from.read(&mut buffer) {
            Ok(0) => return Ok(written),
            Ok(n) => {
                to.write_all(&buffer[..n])?;
                written += n as u64;
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(bad(e)),
        }
    }
}

fn put(from: &mut dyn Read, to: &Path, program: bool, left: &mut u64) -> Result<(), ToolError> {
    create_dir_all(to.parent().ok_or_else(|| bad("no folder"))?).map_err(not_written)?;
    let mode = if program { 0o755 } else { 0o644 };
    let file = OpenOptions::new().write(true).create_new(true).mode(mode).open(to);
    let mut file = file.map_err(not_written)?;
    // Not less than that, whatever the mask of the process says.
    file.set_permissions(Permissions::from_mode(mode))?;
    let written = pour(from, &mut file, *left + 1)?;
    *left = left.checked_sub(written).ok_or_else(|| bad("too large"))?;
    // Or a power cut could leave empty files in a version that looks complete.
    file.sync_all()?;
    Ok(())
}

pub fn unpack(archive: &Path, to: &Path) -> Result<(), ToolError> {
    create_dir_all(to)?;
    let file = BufReader::new(File::open(archive)?);
    if archive.extension().is_some_and(|e| e == "zip") { unzip(file, to) } else { untar(file, to) }
}

fn unzip(file: BufReader<File>, to: &Path) -> Result<(), ToolError> {
    let mut zip = zip::ZipArchive::new(file).map_err(bad)?;
    if zip.len() > MAX_FILES {
        return Err(bad("too many files"));
    }
    let mut left = MAX_SIZE;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(bad)?;
        let path = PathBuf::from(entry.name().map_err(bad)?.into_owned());
        if path.components().any(|c| !matches!(c, Component::Normal(_))) || entry.is_symlink() {
            return Err(bad(path.display()));
        }
        if entry.is_file() {
            let program = entry.unix_mode().is_some_and(|m| m & 0o100 != 0);
            put(&mut entry, &to.join(path), program, &mut left)?;
        }
    }
    Ok(())
}

/// Takes only `ffmpeg` and `ffprobe`. The rest is as large and is not needed.
fn untar(file: BufReader<File>, to: &Path) -> Result<(), ToolError> {
    let xz = lzma_rust2::XzReader::new_mem_limit(file, true, MAX_MEMORY);
    let mut tar = tar::Archive::new(xz.take(MAX_TAR));
    let mut left = MAX_SIZE;
    let mut found = 0;
    for (i, entry) in tar.entries().map_err(bad)?.enumerate() {
        if i >= MAX_FILES {
            return Err(bad("too many files"));
        }
        let mut entry = entry.map_err(bad)?;
        let path = entry.path().map_err(bad)?.into_owned();
        let name =
            ["ffmpeg", "ffprobe"].into_iter().find(|n| path.ends_with(Path::new("bin").join(n)));
        if let Some(name) = name
            && entry.header().entry_type().is_file()
        {
            put(&mut entry, &to.join(name), true, &mut left)?;
            found += 1;
        }
    }
    if found == 2 { Ok(()) } else { Err(bad("ffmpeg is missing")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn zip_with(add: impl FnOnce(&mut zip::ZipWriter<std::fs::File>)) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let mut zip = zip::ZipWriter::new(std::fs::File::create(dir.path().join("a.zip")).unwrap());
        add(&mut zip);
        zip.finish().unwrap();
        dir
    }

    /// A `tar.xz` of entries with a name, a type and a content.
    fn tar_with<'a>(
        entries: impl IntoIterator<Item = (&'a str, tar::EntryType, &'a str)>,
    ) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let file = std::fs::File::create(dir.path().join("a.tar.xz")).unwrap();
        let options = lzma_rust2::XzOptions::with_preset(1);
        let mut tar = tar::Builder::new(lzma_rust2::XzWriter::new(file, options).unwrap());
        for (name, kind, content) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(kind);
            header.set_size(content.len() as u64);
            header.set_mode(0o644);
            tar.append_data(&mut header, name, content.as_bytes()).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap();
        dir
    }

    const FILE: tar::EntryType = tar::EntryType::Regular;
    const FFMPEG: (&str, tar::EntryType, &str) = ("x/bin/ffmpeg", FILE, "one");
    const FFPROBE: (&str, tar::EntryType, &str) = ("x/bin/ffprobe", FILE, "two");

    fn refused(dir: &tempfile::TempDir, name: &str) -> String {
        match unpack(&dir.path().join(name), &dir.path().join("out")) {
            Err(ToolError::Archive(why)) => why,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn nothing_leaves_the_folder() {
        let o = SimpleFileOptions::default();
        for name in ["../evil", "/tmp/rustycast-evil", "a/../../evil"] {
            let dir = zip_with(|z| {
                z.start_file(name, o).unwrap();
                z.write_all(b"x").unwrap();
            });
            let e = unpack(&dir.path().join("a.zip"), &dir.path().join("out")).unwrap_err();
            assert!(matches!(e, ToolError::Archive(_)), "{name}");
            assert!(!dir.path().join("evil").exists());
            assert!(!Path::new("/tmp/rustycast-evil").exists());
        }
        let dir = zip_with(|z| z.add_symlink("link", "/etc", o).unwrap());
        assert!(unpack(&dir.path().join("a.zip"), &dir.path().join("out")).is_err());
    }

    #[test]
    fn programs_stay_programs() {
        use std::os::unix::fs::PermissionsExt;
        let dir = zip_with(|z| {
            z.start_file("tool", SimpleFileOptions::default().unix_permissions(0o4777)).unwrap();
            z.start_file("lib/data", SimpleFileOptions::default().unix_permissions(0o666)).unwrap();
        });
        let out = dir.path().join("out");
        unpack(&dir.path().join("a.zip"), &out).unwrap();
        let mode = |f: &str| out.join(f).metadata().unwrap().permissions().mode() & 0o7777;
        assert_eq!((mode("tool"), mode("lib/data")), (0o755, 0o644));
    }

    #[test]
    fn names_that_clash_are_the_fault_of_the_archive() {
        for names in [["a", "a/b"], ["a/b", "a"]] {
            let dir = zip_with(|z| {
                for name in names {
                    z.start_file(name, SimpleFileOptions::default()).unwrap();
                }
            });
            refused(&dir, "a.zip");
        }
        let dir =
            zip_with(|z| z.start_file("a".repeat(300), SimpleFileOptions::default()).unwrap());
        refused(&dir, "a.zip");
        let dir = tar_with([FFMPEG, FFMPEG, FFPROBE]);
        refused(&dir, "a.tar.xz");
    }

    #[test]
    fn damaged_archives_are_refused() {
        let dir = tar_with([FFMPEG, FFPROBE]);
        let whole = std::fs::read(dir.path().join("a.tar.xz")).unwrap();
        for name in ["a.zip", "a.tar.xz"] {
            for content in [&b"not an archive"[..], &whole[..whole.len() / 2]] {
                let dir = tempfile::tempdir().unwrap();
                std::fs::write(dir.path().join(name), content).unwrap();
                refused(&dir, name);
            }
        }
    }

    #[test]
    fn only_the_programs_of_ffmpeg_are_taken() {
        let dir = tar_with([("x/LICENSE", FILE, "text"), FFMPEG, FFPROBE]);
        let out = dir.path().join("out");
        unpack(&dir.path().join("a.tar.xz"), &out).unwrap();
        assert_eq!(std::fs::read_to_string(out.join("ffprobe")).unwrap(), "two");
        assert_eq!(std::fs::read_dir(out).unwrap().count(), 2);
        // A link is not the program.
        let link = ("x/bin/ffprobe", tar::EntryType::Symlink, "");
        for entries in [vec![FFMPEG], vec![FFMPEG, link]] {
            refused(&tar_with(entries), "a.tar.xz");
        }
    }

    #[test]
    fn too_many_entries_are_refused() {
        let dir = zip_with(|z| {
            for i in 0..=MAX_FILES {
                z.start_file(format!("{i}"), SimpleFileOptions::default()).unwrap();
            }
        });
        assert_eq!(refused(&dir, "a.zip"), "too many files");
        let names: Vec<_> = (0..MAX_FILES).map(|i| format!("x/{i}")).collect();
        let others = names.iter().map(|n| (n.as_str(), FILE, ""));
        let dir = tar_with(others.chain([FFMPEG, FFPROBE]));
        assert_eq!(refused(&dir, "a.tar.xz"), "too many files");
    }

    #[test]
    fn the_size_of_the_content_is_limited() {
        let dir = tempfile::tempdir().unwrap();
        let mut left = 5;
        put(&mut &b"abc"[..], &dir.path().join("a"), false, &mut left).unwrap();
        assert_eq!(left, 2);
        let e = put(&mut &b"abc"[..], &dir.path().join("b"), false, &mut left).unwrap_err();
        assert!(matches!(e, ToolError::Archive(_)), "{e:?}");
    }

    /// Changes the size of the dictionary that the first block of a `.tar.xz` announces.
    fn announce(archive: &Path, code: u8) {
        let mut xz = std::fs::read(archive).unwrap();
        // After the 12 bytes of the stream: size of the header, flags, filter, length, dictionary.
        let end = 12 + (usize::from(xz[12]) + 1) * 4 - 4;
        assert_eq!(xz[13..16], [0, 0x21, 1]);
        xz[16] = code;
        let mut crc = flate2::Crc::new();
        crc.update(&xz[12..end]);
        xz[end..end + 4].copy_from_slice(&crc.sum().to_le_bytes());
        std::fs::write(archive, xz).unwrap();
    }

    #[test]
    fn a_large_dictionary_is_refused() {
        // 32 stands for 256 MiB, as FFmpeg has it, and 33 for 384 MiB.
        let dir = tar_with([FFMPEG, FFPROBE]);
        announce(&dir.path().join("a.tar.xz"), 32);
        unpack(&dir.path().join("a.tar.xz"), &dir.path().join("out")).unwrap();
        let dir = tar_with([FFMPEG, FFPROBE]);
        announce(&dir.path().join("a.tar.xz"), 33);
        let why = refused(&dir, "a.tar.xz");
        assert!(why.contains("mem"), "{why}");
    }

    struct Fails(ErrorKind);

    impl Read for Fails {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(self.0.into())
        }
    }

    impl Write for Fails {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(self.0.into())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn the_disk_and_the_archive_are_told_apart() {
        for kind in [ErrorKind::StorageFull, ErrorKind::QuotaExceeded] {
            let e = pour(&mut &b"abc"[..], &mut Fails(kind), 9).unwrap_err();
            assert!(matches!(e, ToolError::DiskFull), "{e:?}");
            assert!(matches!(ToolError::from(std::io::Error::from(kind)), ToolError::DiskFull));
        }
        let e = pour(&mut &b"abc"[..], &mut Fails(ErrorKind::PermissionDenied), 9).unwrap_err();
        assert!(matches!(e, ToolError::Io(_)), "{e:?}");
        let e = pour(&mut Fails(ErrorKind::InvalidData), &mut Vec::new(), 9).unwrap_err();
        assert!(matches!(e, ToolError::Archive(_)), "{e:?}");
        let mut to = Vec::new();
        assert_eq!(pour(&mut &b"abc"[..], &mut to, 2).unwrap(), 2);
        assert_eq!(to, b"ab");
    }

    #[test]
    fn a_reason_is_one_line() {
        let dir = zip_with(|z| z.start_file("../a\nb", SimpleFileOptions::default()).unwrap());
        assert_eq!(refused(&dir, "a.zip"), "../a b");
    }
}

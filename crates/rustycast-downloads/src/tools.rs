//! The tools on disk.

use std::ffi::{OsStr, OsString};
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::ToolError;
use crate::archive::unpack;
use crate::check::QUICK;
use crate::convert::Ffmpeg;
use crate::memory::{Memory, UNPACK_FFMPEG};
use crate::process::{Cancelled, Limits, ProcessError, command, run};
use crate::release::{self, Asset, Release, fetch, is_version};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Tool {
    YtDlp,
    Ffmpeg,
    Quickjs,
}

#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    #[default]
    Stable,
    Nightly,
}

pub struct Toolbox {
    pub yt_dlp: PathBuf,
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    pub quickjs: PathBuf,
    pub home: PathBuf,
    pub memory: Memory,
}

impl Toolbox {
    pub fn sound(&self) -> Ffmpeg {
        Ffmpeg {
            ffmpeg: self.ffmpeg.clone(),
            ffprobe: self.ffprobe.clone(),
            home: self.home.clone(),
            memory: self.memory.clone(),
        }
    }
}

pub struct Tools {
    root: PathBuf,
    origin: String,
    /// The search path of the system.
    path: OsString,
    unpacker: Option<PathBuf>,
    memory: Memory,
    /// Held while the folder is changed: installations share the one that they work in, and
    /// nothing may be deleted under them.
    busy: Mutex<()>,
}

/// Space that is left alone, like for uploads.
const RESERVE: u64 = 500 << 20;
/// How much larger tools become when they are unpacked, with room to spare.
const GROWTH: u64 = 6;
const UNPACK: Limits =
    Limits { total: Duration::from_secs(900), silence: Duration::from_secs(900) };

impl Tool {
    pub const ALL: [Self; 3] = [Self::YtDlp, Self::Ffmpeg, Self::Quickjs];

    pub fn name(self) -> &'static str {
        match self {
            Self::YtDlp => "yt_dlp",
            Self::Ffmpeg => "ffmpeg",
            Self::Quickjs => "quickjs",
        }
    }

    /// Where the newest release is.
    fn release(self, channel: Channel) -> &'static str {
        match (self, channel) {
            (Self::YtDlp, Channel::Stable) => "yt-dlp/yt-dlp/releases/latest",
            (Self::YtDlp, Channel::Nightly) => "yt-dlp/yt-dlp-nightly-builds/releases/latest",
            // Its newest release can be a build with other file names. This tag always moves along.
            (Self::Ffmpeg, _) => "yt-dlp/FFmpeg-Builds/releases/tags/latest",
            (Self::Quickjs, _) => "quickjs-ng/quickjs/releases/latest",
        }
    }

    /// Name of the file for this platform, and of the program inside.
    fn asset(self) -> Option<(&'static str, &'static str)> {
        Some(match (self, std::env::consts::OS, std::env::consts::ARCH) {
            (Self::YtDlp, "linux", "x86_64") => ("yt-dlp_linux.zip", "yt-dlp_linux"),
            (Self::YtDlp, "linux", "aarch64") => {
                ("yt-dlp_linux_aarch64.zip", "yt-dlp_linux_aarch64")
            }
            (Self::YtDlp, "macos", _) => ("yt-dlp_macos.zip", "yt-dlp_macos"),
            (Self::Ffmpeg, "linux", "x86_64") => {
                ("ffmpeg-master-latest-linux64-gpl.tar.xz", "ffmpeg")
            }
            (Self::Ffmpeg, "linux", "aarch64") => {
                ("ffmpeg-master-latest-linuxarm64-gpl.tar.xz", "ffmpeg")
            }
            (Self::Quickjs, "linux", "x86_64") => ("qjs-linux-x86_64", "qjs"),
            (Self::Quickjs, "linux", "aarch64") => ("qjs-linux-aarch64", "qjs"),
            (Self::Quickjs, "macos", "aarch64") => ("qjs-darwin-arm64", "qjs"),
            (Self::Quickjs, "macos", "x86_64") => ("qjs-darwin-x86_64", "qjs"),
            _ => return None,
        })
    }
}

/// The first part that a version of a tool lacks, if it is not complete.
fn lacks<'a>(tool: Tool, program: &'a str, version: &Path) -> Option<&'a str> {
    let has = |name: &str| version.join(name).is_file();
    let filled = |name: &str| {
        std::fs::read_dir(version.join(name)).is_ok_and(|mut entries| entries.next().is_some())
    };
    match tool {
        _ if !has(program) => Some(program),
        Tool::Ffmpeg if !has("ffprobe") => Some("ffprobe"),
        Tool::YtDlp if !filled("_internal") => Some("_internal"),
        _ => None,
    }
}

pub(crate) fn gone_already(done: std::io::Result<()>) -> std::io::Result<()> {
    match done {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

/// Whether this is a folder itself, not a file and not a link to a folder.
pub(crate) fn is_folder(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_dir())
}

/// Deletes a folder with all in it, a file, or a link but not where it leads. It may be gone
/// already.
fn clear(path: &Path) -> std::io::Result<()> {
    gone_already(if is_folder(path) {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    })
}

/// Deletes a version where it is, its programs first: whatever interrupts this, what is left does
/// not count as installed.
fn delete_version(tool: Tool, version: &Path) -> std::io::Result<()> {
    // Nothing is looked for behind a link.
    if is_folder(version) {
        let programs = match tool {
            Tool::Ffmpeg => [Some("ffmpeg"), Some("ffprobe")],
            _ => [tool.asset().map(|(_, program)| program), None],
        };
        for program in programs.into_iter().flatten() {
            gone_already(std::fs::remove_file(version.join(program)))?;
        }
    }
    clear(version)
}

/// Deletes the folder of a tool where it is, version by version. Goes on after a failure and
/// returns the first one.
fn delete_tool(tool: Tool, folder: &Path) -> std::io::Result<()> {
    if is_folder(folder) {
        let mut first = Ok(());
        // All names first: the folder changes while its entries go away.
        let entries: Vec<_> = std::fs::read_dir(folder)?.collect();
        for entry in entries {
            first = first.and(entry.and_then(|e| delete_version(tool, &e.path())));
        }
        first?;
    }
    clear(folder)
}

pub(crate) fn is_program(path: &Path) -> bool {
    path.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Programs run in other folders, where a relative path would lead somewhere else.
fn absolute(path: PathBuf) -> PathBuf {
    std::path::absolute(&path).unwrap_or(path)
}

/// Why the unpacker did not succeed, from how it ended and what it wrote. See [`Tools::new`].
fn unpacking_failed(e: ProcessError) -> ToolError {
    match e {
        ProcessError::Failed { code: Some(1), .. } => {
            let line = e.to_string();
            if line == ToolError::DiskFull.to_string() {
                ToolError::DiskFull
            } else if let Some(why) =
                line.strip_prefix(&ToolError::Archive(String::new()).to_string())
            {
                ToolError::Archive(why.into())
            } else {
                ToolError::Io(std::io::Error::other(line))
            }
        }
        ProcessError::Killed => ToolError::Memory("the system stopped the unpacking".into()),
        // Rust says this before it ends the program with a signal.
        ProcessError::Failed { code: None, stderr } if stderr.contains("memory allocation of") => {
            ToolError::Memory("unpacking needs more".into())
        }
        // Another signal. A library can also react to a lack of memory with one of its own.
        ProcessError::Failed { code: None, .. } => ToolError::Archive(
            "unpacking was stopped, perhaps because there is not enough memory".into(),
        ),
        ProcessError::Failed { .. } => ToolError::Archive(format!("the unpacker failed: {e}")),
        ProcessError::Start(_)
        | ProcessError::Wait(_)
        | ProcessError::Memory(_)
        | ProcessError::Cancelled => e.into(),
        e => ToolError::Archive(e.to_string()),
    }
}

/// The file of a release for this platform.
fn find_asset(tool: Tool, release: &Release) -> Result<&Asset, ToolError> {
    let (name, _) = tool.asset().ok_or(ToolError::Unsupported)?;
    let asset = release.assets.iter().find(|a| a.name == name);
    asset.ok_or_else(|| ToolError::Download(format!("{name} is missing")))
}

/// FFmpeg and ffprobe in the same folder of the search path.
fn find_ffmpeg(path: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter(|d| d.is_absolute())
        .find(|d| is_program(&d.join("ffmpeg")) && is_program(&d.join("ffprobe")))
}

impl Tools {
    /// `path` replaces the search path of the system.
    ///
    /// `unpacker` is a program that is run as `unpacker unpack <archive> <folder>`, both paths
    /// absolute; without one, archives are unpacked in this process. It has to call
    /// [`unpack`](crate::archive::unpack) with them and then:
    ///
    /// - on success, exit with status 0;
    /// - on failure, write the `Display` text of the [`ToolError`] as the last line of its standard
    ///   error, and exit with status 1. That text alone, without "Error:" or a time before it.
    pub fn new(
        root: PathBuf,
        origin: String,
        path: Option<OsString>,
        unpacker: Option<PathBuf>,
    ) -> Self {
        let path = path.or_else(|| std::env::var_os("PATH")).unwrap_or_default();
        let (root, unpacker) = (absolute(root), unpacker.map(absolute));
        Self { root, origin, path, unpacker, memory: Memory::system(), busy: Mutex::new(()) }
    }

    /// Looks at the memory somewhere else than on this machine.
    pub fn with_memory(self, memory: Memory) -> Self {
        Self { memory, ..self }
    }

    /// The folder with the FFmpeg of the system. Looked for each time: it can be installed and
    /// removed while the server runs.
    fn system(&self) -> Option<PathBuf> {
        find_ffmpeg(&self.path)
    }

    /// The folder of a version. A version is only ever one name, so this stays inside the folder of
    /// its tool.
    fn folder(&self, tool: Tool, version: &str) -> Result<PathBuf, ToolError> {
        if !is_version(version) {
            return Err(ToolError::Download("the version has an unusual name".into()));
        }
        Ok(self.root.join(tool.name()).join(version))
    }

    /// Whether the folder of a tool is somewhere else. Nothing is changed through such a link.
    fn is_link(&self, tool: Tool) -> bool {
        self.root.join(tool.name()).is_symlink()
    }

    /// The new version appears completely or not at all. Other versions are not touched.
    ///
    /// A version that is there and complete is left as it is: all its programs, and for yt-dlp a
    /// folder `_internal` with something in it. Damage deeper inside that folder is not seen here.
    /// Whoever finds that the check of a version fails has to [`delete`](Self::delete) it before
    /// installing it again.
    pub fn install(
        &self,
        tool: Tool,
        release: &Release,
        cancelled: Cancelled,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(), ToolError> {
        let (_, program) = tool.asset().ok_or(ToolError::Unsupported)?;
        let asset = find_asset(tool, release)?;
        let target = self.folder(tool, &release.version)?;
        let _one = self.lock();
        // What an interrupted installation or deletion left goes first.
        self.clear_leftovers();
        if self.is_link(tool) {
            return Err(std::io::Error::other("the folder of the tool is a link").into());
        }
        if lacks(tool, program, &target).is_none() {
            return Ok(());
        }
        // Incomplete: something deleted a part of it.
        self.take_away(tool, &target)?;
        // What stays in the trash takes space but disturbs nothing, and is tried again later.
        let _ = clear(&self.root.join("trash"));
        // Beside the folders of the tools, so that renaming works and nothing is mistaken for one.
        let work = self.root.join("new");
        std::fs::create_dir_all(&work)?;
        std::fs::create_dir_all(self.root.join(tool.name()))?;
        let result = self.build(tool, asset, &work, &target, cancelled, progress);
        let _ = std::fs::remove_dir_all(&work);
        result
    }

    /// Looks for everything that would keep these releases from being installed, before anything is
    /// downloaded for them.
    pub fn prepare(
        &self,
        wanted: &[(Tool, Release)],
        cancelled: Cancelled,
    ) -> Result<(), ToolError> {
        let missing = |(tool, release): &&(Tool, Release)| !self.has(*tool, &release.version);
        let wanted: Vec<_> = wanted.iter().filter(missing).collect();
        if wanted.is_empty() {
            return Ok(());
        }
        let mut size = 0u64;
        for (tool, release) in wanted {
            self.enough_memory(*tool, cancelled)?;
            size = size.saturating_add(find_asset(*tool, release)?.size);
        }
        self.allows_programs(cancelled)?;
        self.room(size)
    }

    /// Runs a program that does nothing where the tools will be.
    fn allows_programs(&self, cancelled: Cancelled) -> Result<(), ToolError> {
        let home = self.home();
        std::fs::create_dir_all(&home)?;
        let program = home.join("nothing");
        let made = std::fs::write(&program, "#!/bin/sh\n")
            .and_then(|()| std::fs::set_permissions(&program, Permissions::from_mode(0o755)));
        let ran = made.map_err(ToolError::from).and_then(|()| {
            match run(command(&program, &home), QUICK, &self.memory, cancelled, &mut |_| {}) {
                // Without a shell this says nothing about the folder.
                Err(ProcessError::Start(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                ran => Ok(ran.map(drop)?),
            }
        });
        let _ = std::fs::remove_file(&program);
        ran
    }

    /// Whether there is enough space and memory to install a release. Space that could be made by
    /// deleting something does not count.
    pub fn room_for(
        &self,
        tool: Tool,
        release: &Release,
        cancelled: Cancelled,
    ) -> Result<(), ToolError> {
        self.enough_memory(tool, cancelled)?;
        self.room(find_asset(tool, release)?.size)
    }

    /// Whether there is enough space to install files of this size together.
    fn room(&self, size: u64) -> Result<(), ToolError> {
        let stat = rustix::fs::statvfs(&self.root).map_err(std::io::Error::from)?;
        let free = stat.f_bavail.saturating_mul(stat.f_frsize);
        let needed = size.saturating_mul(GROWTH).saturating_add(RESERVE);
        if free < needed { Err(ToolError::NoRoom { needed, free }) } else { Ok(()) }
    }

    /// Whether there is enough to unpack a tool. The others need next to nothing.
    fn enough_memory(&self, tool: Tool, cancelled: Cancelled) -> Result<(), ToolError> {
        if tool == Tool::Ffmpeg { self.memory.need(UNPACK_FFMPEG, cancelled) } else { Ok(()) }
    }

    fn build(
        &self,
        tool: Tool,
        asset: &Asset,
        work: &Path,
        target: &Path,
        cancelled: Cancelled,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(), ToolError> {
        self.enough_memory(tool, cancelled)?;
        self.room(asset.size)?;
        let (_, program) = tool.asset().ok_or(ToolError::Unsupported)?;
        let file = work.join(&asset.name);
        fetch(asset, &file, cancelled, progress)?;
        // Unpacking in this process cannot be interrupted, so it is asked before and after.
        let go_on = || if cancelled() { Err(ToolError::Cancelled) } else { Ok(()) };
        go_on()?;
        // The download took a while.
        self.enough_memory(tool, cancelled)?;
        let out = work.join("out");
        if !asset.name.contains('.') {
            std::fs::create_dir(&out)?;
            std::fs::rename(&file, out.join(program))?;
        } else if let Some(unpacker) = &self.unpacker {
            // FFmpeg needs 256 MB of memory to unpack. This process may be ended, not the radio.
            let mut c = command(unpacker, work);
            c.arg("unpack").arg(&file).arg(&out);
            run(c, UNPACK, &self.memory, cancelled, &mut |_| {}).map_err(unpacking_failed)?;
        } else {
            unpack(&file, &out)?;
        }
        if let Some(part) = lacks(tool, program, &out) {
            return Err(ToolError::Archive(format!("{part} is missing")));
        }
        // Whatever the archive says.
        std::fs::set_permissions(out.join(program), Permissions::from_mode(0o755))?;
        go_on()?;
        Ok(std::fs::rename(out, target)?)
    }

    /// Where the programs are. `version` tells which one of each tool to use.
    pub fn toolbox(&self, version: &dyn Fn(Tool) -> Option<String>) -> Result<Toolbox, ToolError> {
        let find = |tool: Tool| {
            let missing = || ToolError::Test(format!("{} is missing", tool.name()));
            let folder = self.folder(tool, &version(tool).ok_or_else(missing)?)?;
            let (_, program) = tool.asset().ok_or(ToolError::Unsupported)?;
            match lacks(tool, program, &folder) {
                None => Ok((folder.join(program), folder)),
                Some(_) => Err(missing()),
            }
        };
        let (ffmpeg, ffprobe) = match self.system() {
            Some(dir) => (dir.join("ffmpeg"), dir.join("ffprobe")),
            None => {
                let (ffmpeg, folder) = find(Tool::Ffmpeg)?;
                (ffmpeg, folder.join("ffprobe"))
            }
        };
        let (yt_dlp, quickjs) = (find(Tool::YtDlp)?.0, find(Tool::Quickjs)?.0);
        let home = self.home();
        std::fs::create_dir_all(&home)?;
        Ok(Toolbox { yt_dlp, quickjs, ffmpeg, ffprobe, home, memory: self.memory.clone() })
    }

    /// Only what reads and writes sound: of the system, or else a version that was installed. `home`
    /// is where the programs run.
    pub fn sound(&self, version: Option<&str>, home: PathBuf) -> Option<Ffmpeg> {
        let folder = self.system().or_else(|| {
            let version = version.filter(|v| self.has(Tool::Ffmpeg, v))?;
            self.folder(Tool::Ffmpeg, version).ok()
        })?;
        let (ffmpeg, ffprobe) = (folder.join("ffmpeg"), folder.join("ffprobe"));
        Some(Ffmpeg { ffmpeg, ffprobe, home, memory: self.memory.clone() })
    }

    /// Whether a version is there and complete. See [`install`](Self::install) for what that means.
    pub fn has(&self, tool: Tool, version: &str) -> bool {
        self.folder(tool, version).is_ok_and(|folder| {
            tool.asset().is_some_and(|(_, program)| lacks(tool, program, &folder).is_none())
        })
    }

    /// Where the programs run and write, like in [`Toolbox::home`], even if no tool is there.
    pub fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        self.busy.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Moves a version or the folder of a tool into the trash, so that it is gone at once and is
    /// never seen half deleted. What is not there needs nothing.
    fn move_to_trash(&self, path: &Path) -> std::io::Result<()> {
        if path.symlink_metadata().is_err() {
            return Ok(());
        }
        let trash = self.root.join("trash");
        // Through a link, things would be moved out of the folder.
        if trash.is_symlink() {
            clear(&trash)?;
        }
        std::fs::create_dir_all(&trash)?;
        // Something that could not be deleted earlier may still be there.
        let mut n = 0u32;
        let mut to = trash.join("0");
        while to.symlink_metadata().is_ok() {
            n += 1;
            to = trash.join(n.to_string());
        }
        std::fs::rename(path, to)
    }

    /// Gets a version out of the way: into the trash, or if that fails, as on a full disk, by
    /// deleting it where it is.
    fn take_away(&self, tool: Tool, version: &Path) -> std::io::Result<()> {
        self.move_to_trash(version).or_else(|_| delete_version(tool, version))
    }

    fn clear_leftovers(&self) {
        for name in ["new", "trash"] {
            let _ = clear(&self.root.join(name));
        }
    }

    /// Clears what an interrupted installation or deletion left. For the start of the server.
    ///
    /// Waits for a running installation, which can take many minutes: cancel it first, and do not
    /// call this on an async worker.
    pub fn tidy(&self) {
        let _one = self.lock();
        self.clear_leftovers();
    }
}

impl Tools {
    pub fn system_ffmpeg(&self) -> bool {
        self.system().is_some()
    }

    pub fn needed(&self) -> Vec<Tool> {
        let system = self.system_ffmpeg();
        Tool::ALL.into_iter().filter(|t| *t != Tool::Ffmpeg || !system).collect()
    }

    pub fn latest(
        &self,
        tool: Tool,
        channel: Channel,
        cancelled: Cancelled,
    ) -> Result<Release, ToolError> {
        release::latest_unless(cancelled, &self.origin, tool.release(channel))
    }

    /// Deletes one version. It may be gone already.
    ///
    /// Waits for a running installation, which can take many minutes: cancel it first, and do not
    /// call this on an async worker.
    pub fn delete(&self, tool: Tool, version: &str) -> Result<(), ToolError> {
        let version = self.folder(tool, version)?;
        let _one = self.lock();
        if self.is_link(tool) {
            return Err(std::io::Error::other("the folder of the tool is a link").into());
        }
        if version.symlink_metadata().is_ok() {
            self.take_away(tool, &version)?;
            let _ = clear(&self.root.join("trash"));
        }
        Ok(())
    }

    /// Deletes all versions of a tool except these. What cannot be deleted may stay, but may no
    /// longer be complete.
    ///
    /// Waits for a running installation, which can take many minutes: cancel it first, and do not
    /// call this on an async worker.
    pub fn keep(&self, tool: Tool, versions: &[&str]) {
        let _one = self.lock();
        if self.is_link(tool) {
            return;
        }
        let Ok(entries) = std::fs::read_dir(self.root.join(tool.name())) else { return };
        // All names first: the folder changes while its entries move away.
        let entries: Vec<_> = entries.flatten().collect();
        for entry in entries {
            if !versions.iter().any(|v| entry.file_name() == *v) {
                let _ = self.take_away(tool, &entry.path());
            }
        }
        let _ = clear(&self.root.join("trash"));
    }

    /// Deletes all tools and the folder itself. After a failure it deletes what it still can, and
    /// returns the first error.
    ///
    /// Waits for a running installation, which can take many minutes: cancel it first, and do not
    /// call this on an async worker.
    pub fn remove(&self) -> std::io::Result<()> {
        let _one = self.lock();
        let mut first = Ok(());
        for tool in Tool::ALL {
            let folder = self.root.join(tool.name());
            let gone = self.move_to_trash(&folder).or_else(|_| delete_tool(tool, &folder));
            first = first.and(gone);
        }
        // Before the folder itself: if that is a link, deleting it leaves what is in it.
        for name in ["trash", "new", "home"] {
            first = first.and(clear(&self.root.join(name)));
        }
        // Not after a failure: this deletes in any order, and could leave half a version.
        first?;
        clear(&self.root)
    }
}

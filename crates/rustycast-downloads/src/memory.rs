//! How much memory is left. A program that takes the last of it does not only end itself: before
//! the kernel ends anything, it takes away the program code of the server and reads it again and
//! again, and the radio is silent for many seconds. So programs end while there is still some left.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::ToolError;
use crate::process::Cancelled;

const MB: u64 = 1 << 20;

/// What the tools leave alone. Measured on 2026-12-26 with cgroups of 288 to 512 MB: down to 48 MB
/// the server keeps all of its code in memory, below that it loses it, and below 16 MB nothing is
/// heard for 4 to 22 seconds. QuickJS takes up to 14 MB in 0.1 seconds, twice as long as `run`
/// waits between two looks.
pub const KEEP: u64 = 64 * MB;
/// What unpacking FFmpeg takes: 257 MB, nearly all of it for the dictionary of the archive. The last
/// half comes at once, faster than anybody can look, so this has to be known before.
pub(crate) const UNPACK_FFMPEG: u64 = 257 * MB;
/// What yt-dlp and QuickJS take together for one video of YouTube: 345 to 350 MB.
pub(crate) const YOUTUBE: u64 = 350 * MB;

/// How long there has to be too little before something is refused. The kernel can tell the memory
/// that it can give back up to 2 seconds late. See [`left`]: that knows better, but only about
/// cgroups that can be seen. In LXC, the limit can be outside of them.
const LATE: Duration = Duration::from_millis(2500);

/// Where the numbers are read. The place of the server among the cgroups is looked up only once:
/// it does not change, and the kernel takes a lock to tell it.
#[derive(Clone, Debug, PartialEq)]
pub struct Memory {
    machine: PathBuf,
    /// The cgroup of the server and all above it.
    groups: Vec<PathBuf>,
    patience: Duration,
}

impl Memory {
    pub fn system() -> Self {
        Self { patience: LATE, ..Self::at(Path::new("/")) }
    }

    /// With the folders `proc` and `sys` of `root`, for tests. The numbers there are never late.
    pub fn at(root: &Path) -> Self {
        let own = std::fs::read_to_string(root.join("proc/self/cgroup")).unwrap_or_default();
        let top = root.join("sys/fs/cgroup");
        let groups = above(&own).map(|group| top.join(group)).collect();
        Self { machine: root.join("proc/meminfo"), groups, patience: Duration::ZERO }
    }

    /// In bytes: what the machine has left, or less if a cgroup allows less. `None` if nothing can
    /// be read, as on other systems. Then nothing is limited.
    pub fn available(&self) -> Option<u64> {
        let own = self.groups.first().and_then(|group| Used::of(group));
        let groups = self.groups.iter().filter_map(|group| {
            // Most have no limit. The rest is not read for them.
            let max = read(&group.join("memory.max"))?.trim().parse().ok()?;
            let all = Used::of(group)?;
            Some(left(max, all, own.unwrap_or(all)))
        });
        groups.chain(read(&self.machine).as_deref().and_then(of_machine)).min()
    }

    /// What is left, if that is too little to go on. For a program that runs: what it takes is not
    /// told late. See [`wait_for`](Self::wait_for) for the start.
    pub(crate) fn short(&self) -> Option<u64> {
        self.available().filter(|left| *left < KEEP)
    }

    /// Looks for a while whether this much is left. Otherwise, or if it is cancelled, it gives what
    /// there is.
    pub(crate) fn wait_for(&self, needed: u64, cancelled: Cancelled) -> Result<(), u64> {
        let start = Instant::now();
        while let Some(left) = self.available().filter(|left| *left < needed) {
            if cancelled() || start.elapsed() >= self.patience {
                return Err(left);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }

    /// Whether something can start that takes this much at its peak.
    pub(crate) fn need(&self, peak: u64, cancelled: Cancelled) -> Result<(), ToolError> {
        let needed = peak + KEEP;
        self.wait_for(needed, cancelled).map_err(|left| {
            if cancelled() {
                return ToolError::Cancelled;
            }
            let (needed, left) = (needed / MB, left / MB);
            ToolError::Memory(format!("{needed} MB have to be free, and there are {left} MB"))
        })
    }
}

/// Why a program was ended while this many bytes were left.
pub(crate) fn ended_with(left: u64) -> String {
    format!("only {} MB were left, and the radio needs {} MB", left / MB, KEEP / MB)
}

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// The number after a name, as in `/proc/meminfo` and `memory.stat`.
fn field(text: &str, name: &str) -> Option<u64> {
    let rest = text.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix([' ', ':']))?;
    rest.split_whitespace().next()?.parse().ok()
}

fn of_machine(meminfo: &str) -> Option<u64> {
    Some(field(meminfo, "MemAvailable")? * 1024)
}

/// What a cgroup and those below it use, in bytes.
#[derive(Clone, Copy)]
struct Used {
    all: u64,
    /// The part that the kernel gives back when memory is needed: what keeps files, and half of
    /// what it keeps about them, because the rest can be in use. `MemAvailable` counts alike.
    cache: u64,
}

impl Used {
    fn of(group: &Path) -> Option<Self> {
        Self::from(&read(&group.join("memory.current"))?, &read(&group.join("memory.stat"))?)
    }

    fn from(current: &str, stat: &str) -> Option<Self> {
        let files = field(stat, "active_file")? + field(stat, "inactive_file")?;
        let cache = files + field(stat, "slab_reclaimable").unwrap_or(0) / 2;
        Some(Self { all: current.trim().parse().ok()?, cache })
    }
}

/// What a cgroup can still take. `own` is the one of the server and its tools, in it or the same.
///
/// The kernel adds up `memory.stat` of the groups above only every 2 seconds: measured, up to 327 MB
/// of cache were missing, and up to 51 MB were already gone. That of the own group is up to date, and
/// so is every `memory.current`. Together they say between which limits the cache must be.
fn left(max: u64, group: Used, own: Used) -> u64 {
    let others = group.all.saturating_sub(own.all);
    let cache = group.cache.clamp(own.cache, own.cache + others);
    max.saturating_sub(group.all.saturating_sub(cache))
}

/// The folders of a cgroup and of those above it, from `/proc/self/cgroup`. Those of version 1 have
/// other files, and are not looked at.
fn above(own: &str) -> impl Iterator<Item = &Path> {
    let own = own.lines().find_map(|line| line.strip_prefix("0::/"));
    // Seen from a container, a cgroup outside of it starts with "..". Only the top is known then.
    let own = own.map(|path| if path.starts_with("..") { "" } else { path });
    own.into_iter().flat_map(|path| Path::new(path).ancestors())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::set_memory;
    use crate::process::{Limits, ProcessError, command, run};

    const MEMINFO: &str = "MemTotal:        8124256 kB\nMemFree:          301508 kB\n\
        MemAvailable:    6291456 kB\nBuffers:          112640 kB\n";
    const STAT: &str = "anon 285212672\nfile 209715200\nfile_mapped 33554432\n\
        inactive_anon 285208576\nactive_anon 4096\ninactive_file 104857600\nactive_file 83886080\n";

    fn write(root: &Path, file: &str, text: &str) {
        let file = root.join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    #[test]
    fn the_numbers_of_the_kernel_are_read() {
        assert_eq!(of_machine(MEMINFO), Some(6 << 30));
        assert_eq!(of_machine("MemTotal: 1 kB\n"), None);
        let used = Used::from("524288000\n", STAT).unwrap();
        assert_eq!((used.all, used.cache), (500 * MB, 180 * MB));
        assert!(Used::from("nonsense", STAT).is_none() && Used::from("1", "anon 1\n").is_none());
        assert_eq!(left(512 * MB, used, used), 192 * MB);
        // What the kernel knows about a large library.
        let known = format!("{STAT}slab_reclaimable 62914560\nslab_unreclaimable 41943040\n");
        let known = Used::from("524288000\n", &known).unwrap();
        assert_eq!((known.cache, left(512 * MB, known, known)), (210 * MB, 222 * MB));
        // The limit can be lowered, and the numbers are not read at the same moment.
        assert_eq!(left(MB, used, used), 0);
        let small = Used { all: 4096, ..used };
        assert_eq!(left(512 * MB, small, small), 512 * MB);
    }

    #[test]
    fn all_cgroups_above_count() {
        let all = |own| above(own).map(|p| p.to_str().unwrap()).collect::<Vec<_>>();
        assert_eq!(
            all("0::/system.slice/a.service\n"),
            ["system.slice/a.service", "system.slice", ""]
        );
        // Version 1 and 2 at the same time.
        assert_eq!(all("5:memory:/docker/x\n0::/x\n"), ["x", ""]);
        assert_eq!(all("0::/\n"), [""]);
        assert_eq!(all("0::/../../other\n"), [""]);
        assert_eq!(all("5:memory:/docker/x\n"), [""; 0]);
        assert_eq!(all(""), [""; 0]);
    }

    #[test]
    fn the_smallest_number_counts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(Memory::at(root).available(), None);
        assert!(Memory::at(root).need(u64::MAX / 2, &|| false).is_ok());
        assert_eq!(Memory::at(root).short(), None);

        write(root, "proc/meminfo", MEMINFO);
        assert_eq!(Memory::at(root).available(), Some(6 << 30));

        write(root, "proc/self/cgroup", "0::/system.slice/radio.service\n");
        let group = "sys/fs/cgroup/system.slice/radio.service";
        for (group, max, current) in [
            // The top of a real machine has no such files.
            ("sys/fs/cgroup/system.slice", "536870912\n", "524288000\n"),
            (group, "max\n", "4096\n"),
        ] {
            write(root, &format!("{group}/memory.max"), max);
            write(root, &format!("{group}/memory.current"), current);
            write(root, &format!("{group}/memory.stat"), STAT);
        }
        let memory = Memory::at(root);
        assert_eq!(memory.available(), Some(192 * MB));
        write(root, &format!("{group}/memory.max"), "209715200\n");
        write(root, &format!("{group}/memory.current"), "367001600\n");
        assert_eq!((memory.available(), memory.short()), (Some(30 * MB), Some(30 * MB)));
        write(root, "proc/meminfo", "MemAvailable: 1024 kB\n");
        assert_eq!(memory.available(), Some(MB));
    }

    #[test]
    fn late_statistics_of_a_cgroup_above_do_not_count() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "proc/self/cgroup", "0::/radio.service\n");
        write(root, "sys/fs/cgroup/memory.max", &(512 * MB).to_string());
        let left = |all: u64, cache: u64, own: u64, own_cache: u64| {
            for (group, current, cache) in [("", all, cache), ("/radio.service", own, own_cache)] {
                let group = format!("sys/fs/cgroup{group}");
                write(root, &format!("{group}/memory.current"), &(current * MB).to_string());
                let stat = format!("active_file 0\ninactive_file {}\n", cache * MB);
                write(root, &format!("{group}/memory.stat"), &stat);
            }
            Memory::at(root).available().map(|left| left / MB)
        };
        assert_eq!(left(368, 330, 346, 324), Some(474));
        // Measured: what the server read a moment ago is not in the statistics above yet.
        assert_eq!(left(368, 234, 346, 324), Some(468));
        // The other way: cache that was given back to a program that grows is still in them.
        assert_eq!(left(500, 300, 480, 30), Some(62));
    }

    #[test]
    fn what_is_missing_is_named() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "proc/meminfo", &format!("MemAvailable: {} kB\n", 100 << 10));
        let memory = Memory::at(dir.path());
        assert!(memory.need(36 * MB, &|| false).is_ok() && memory.short().is_none());
        let e = memory.need(37 * MB, &|| false).unwrap_err();
        assert_eq!((e.code(), e.is_damage()), ("memory", false));
        assert_eq!(
            e.to_string(),
            "there is not enough memory: 101 MB have to be free, and there are 100 MB"
        );
    }

    #[test]
    fn numbers_that_come_late_are_waited_for() {
        let dir = tempfile::tempdir().unwrap();
        let set = |left: u64| {
            let text = format!("MemAvailable: {} kB\n", left << 10);
            // At once, or nothing could be read in between.
            write(dir.path(), "proc/new", &text);
            let file = |name| dir.path().join("proc").join(name);
            std::fs::rename(file("new"), file("meminfo")).unwrap();
        };
        let memory = |patience| Memory {
            patience: Duration::from_millis(patience),
            ..Memory::at(dir.path())
        };
        set(100);
        let start = Instant::now();
        assert_eq!(memory(300).need(100 * MB, &|| false).unwrap_err().code(), "memory");
        assert!(start.elapsed() >= Duration::from_millis(300));
        // From here on, waiting to the end would take a minute.
        let soon = || start.elapsed() > Duration::from_millis(500);
        assert_eq!(memory(60_000).need(100 * MB, &soon).unwrap_err().code(), "cancelled");
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(150));
                set(164);
            });
            memory(60_000).need(100 * MB, &|| false).unwrap();
        });
        assert!(start.elapsed() < Duration::from_secs(30), "{:?}", start.elapsed());
        assert_eq!(
            (Memory::system().patience, Memory::at(dir.path()).patience),
            (LATE, Duration::ZERO)
        );
    }

    #[test]
    fn only_the_start_of_a_program_waits() {
        let dir = tempfile::tempdir().unwrap();
        set_memory(dir.path(), 10);
        let memory = Memory { patience: Duration::from_secs(60), ..Memory::at(dir.path()) };
        let total = Duration::from_secs(20);
        let run = |script: &str, cancelled: Cancelled| {
            let mut c = command(Path::new("/bin/sh"), dir.path());
            c.args(["-c", script]);
            run(c, Limits { total, silence: total }, &memory, cancelled, &mut |_| {})
        };
        let start = Instant::now();
        let soon = || start.elapsed() > Duration::from_millis(200);
        let e = run("echo > ran", &soon).unwrap_err();
        assert!(matches!(e, ProcessError::Cancelled), "{e:?}");
        assert!(!dir.path().join("ran").exists());
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(150));
                set_memory(dir.path(), 1000);
            });
            run("echo > ran", &|| false).unwrap();
        });
        assert!(dir.path().join("ran").exists());
        // What a program takes is not late.
        let e = run("echo 'MemAvailable: 40960 kB' > proc/meminfo; sleep 60", &|| false);
        assert!(matches!(e, Err(ProcessError::Memory(_))), "{e:?}");
        assert!(start.elapsed() < Duration::from_secs(15), "{:?}", start.elapsed());
    }

    /// On the machine that the tests run on. Fails if the kernel names things in another way.
    #[test]
    fn linux_has_an_answer() {
        assert_eq!(Memory::system().available().is_some(), cfg!(target_os = "linux"));
    }
}

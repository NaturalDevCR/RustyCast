//! Runs programs with limits, so that they cannot hold up the server or fill its memory. Each one
//! runs in its own process group, which ends with `run`. A program that leaves the group on purpose
//! is not followed, and nothing here runs if the server itself is killed.

use std::io::Read;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process_group, setpriority_pgrp};

use crate::memory::{KEEP, Memory, ended_with};

/// How often to look at the program and at the memory that is left. See [`KEEP`].
const STEP: Duration = Duration::from_millis(50);
/// How much later than the program the server may notice that both have to end. systemd sends the
/// signal to all at the same moment.
const LATE: Duration = Duration::from_millis(500);
/// How long to wait for more output after the end of the program.
const GRACE: Duration = Duration::from_secs(2);
const CHUNK: usize = 64 << 10;
const MAX_STDOUT: usize = 64 << 20;
const MAX_STDERR: usize = 64 << 10;

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub total: Duration,
    /// Longest time without any output.
    pub silence: Duration,
}

#[derive(Debug, Default)]
pub struct Output {
    pub stdout: String,
    /// Only the end, if there is much.
    pub stderr: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ProcessError {
    #[error("cannot start: {0}")]
    Start(std::io::Error),
    #[error("{}", last_line(stderr))]
    Failed { code: Option<i32>, stderr: String },
    #[error("it took too long")]
    TimedOut,
    /// With SIGKILL or SIGTERM, and the server goes on. Usually by the kernel or by a program like
    /// `earlyoom`, when there is not enough memory.
    #[error("the system stopped it, perhaps because there is not enough memory")]
    Killed,
    /// Ended here, with this many bytes left, before the radio suffers.
    #[error("{}", ended_with(*.0))]
    Memory(u64),
    #[error("cancelled")]
    Cancelled,
    #[error("it wrote too much")]
    TooMuch,
    #[error("cannot wait for it: {0}")]
    Wait(std::io::Error),
}

fn last_line(text: &str) -> &str {
    text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("it stopped without an explanation")
}

pub type Cancelled<'a> = &'a (dyn Fn() -> bool + Sync);

/// A command that sees nothing of the environment of the server except proxies.
pub fn command(program: &Path, home: &Path) -> Command {
    let mut c = Command::new(program);
    c.env_clear().env("HOME", home).env("TMPDIR", home).env("LANG", "C.UTF-8");
    c.env("PATH", "/usr/local/bin:/usr/bin:/bin").current_dir(home);
    for name in ["http_proxy", "https_proxy", "no_proxy", "HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY"] {
        if let Some(value) = std::env::var_os(name) {
            c.env(name, value);
        }
    }
    c
}

/// Ends the program and everything that it started.
struct Group {
    child: Child,
    /// Once reaped, its number may be given to another program.
    reaped: bool,
}

impl Group {
    fn pid(&self) -> Option<Pid> {
        i32::try_from(self.child.id()).ok().and_then(Pid::from_raw)
    }

    fn end(&self) {
        if let Some(pid) = self.pid() {
            let _ = kill_process_group(pid, Signal::KILL);
        }
    }

    fn try_wait(&mut self) -> Result<Option<ExitStatus>, ProcessError> {
        let status = self.child.try_wait().map_err(ProcessError::Wait)?;
        if status.is_some() {
            self.reaped = true;
            // At once, while the number is still fresh: what it left running holds the output open.
            self.end();
        }
        Ok(status)
    }

    /// Music comes first. Failures do not matter: some containers forbid it.
    fn step_back(&self) {
        // Without a number, the priority of the server itself would change.
        let Some(pid) = self.pid() else { return };
        let _ = setpriority_pgrp(Some(pid), 19);
        #[cfg(target_os = "linux")]
        let _ = std::fs::write(format!("/proc/{pid}/oom_score_adj"), "1000");
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        // Not reaped, even if it has ended: the number is still its own, so the group is too.
        if !self.reaped {
            self.end();
            // In case it moved to another group, or the wait would never return.
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

enum Chunk {
    Out(Vec<u8>),
    Err(Vec<u8>),
}

/// Sends what arrives as it arrives, with or without ends of lines.
fn read(mut from: impl Read + Send + 'static, to: SyncSender<Chunk>, wrap: fn(Vec<u8>) -> Chunk) {
    std::thread::spawn(move || {
        let mut buffer = vec![0; CHUNK];
        loop {
            match from.read(&mut buffer) {
                Ok(0) => return,
                Ok(n) => {
                    if to.send(wrap(buffer[..n].to_vec())).is_err() {
                        return;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return,
            }
        }
    });
}

#[derive(Default)]
struct Stdout {
    bytes: Vec<u8>,
    /// Where the line that is not complete yet starts.
    line: usize,
}

impl Stdout {
    fn add(&mut self, chunk: &[u8], on_line: &mut dyn FnMut(&str)) -> Result<(), ProcessError> {
        if self.bytes.len() + chunk.len() > MAX_STDOUT {
            return Err(ProcessError::TooMuch);
        }
        // Only the new bytes are searched, so that one very long line costs no more than many.
        let mut from = self.bytes.len();
        self.bytes.extend_from_slice(chunk);
        while let Some(i) = self.bytes[from..].iter().position(|b| matches!(b, b'\n' | b'\r')) {
            let end = from + i;
            // The "\n" of "\r\n" ends nothing new, even if it came in a later chunk.
            if !(self.bytes[end] == b'\n' && self.bytes[..end].ends_with(b"\r")) {
                on_line(&String::from_utf8_lossy(&self.bytes[self.line..end]));
            }
            from = end + 1;
            self.line = from;
        }
        Ok(())
    }

    /// Delivers a last line without an end, and gives the whole text.
    fn finish(self, on_line: &mut dyn FnMut(&str)) -> String {
        if self.line < self.bytes.len() {
            on_line(&String::from_utf8_lossy(&self.bytes[self.line..]));
        }
        text(self.bytes)
    }
}

fn keep_end(kept: &mut Vec<u8>, chunk: &[u8]) {
    kept.extend_from_slice(chunk);
    if kept.len() > MAX_STDERR {
        let mut cut = kept.len() - MAX_STDERR;
        // Not in the middle of a character: these bytes only continue one.
        while kept.get(cut).is_some_and(|b| b & 0xC0 == 0x80) {
            cut += 1;
        }
        kept.drain(..cut);
    }
}

/// Copies only if something is not UTF-8.
fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

fn spawn(command: &mut Command) -> Result<Child, ProcessError> {
    // Another thread that starts a program right now can hold a file open that was just written.
    for _ in 0..40 {
        match command.spawn() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(STEP)
            }
            other => return other.map_err(ProcessError::Start),
        }
    }
    command.spawn().map_err(ProcessError::Start)
}

/// Whether the server stops, now or in a moment.
pub(crate) fn stopping(cancelled: Cancelled) -> bool {
    let start = Instant::now();
    while !cancelled() {
        if start.elapsed() > LATE {
            return false;
        }
        std::thread::sleep(LATE / 25);
    }
    true
}

/// Waits for the end. `on_line` receives each line of the standard output without its end. Nobody
/// looks at the memory while it works, so it must not take long.
///
/// Nothing is started if `cancelled` says so already, or if there is too little memory for a while.
/// The program ends as soon as there is too little left.
pub fn run(
    mut command: Command,
    limits: Limits,
    memory: &Memory,
    cancelled: Cancelled,
    on_line: &mut dyn FnMut(&str),
) -> Result<Output, ProcessError> {
    let enough = memory.wait_for(KEEP, cancelled);
    if cancelled() {
        return Err(ProcessError::Cancelled);
    }
    enough.map_err(ProcessError::Memory)?;
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0);
    let mut group = Group { child: spawn(&mut command)?, reaped: false };
    group.step_back();
    // Small, so that a program that writes fast waits instead of filling the memory.
    let (to, chunks) = sync_channel(16);
    read(group.child.stdout.take().expect("piped"), to.clone(), Chunk::Out);
    read(group.child.stderr.take().expect("piped"), to, Chunk::Err);

    let start = Instant::now();
    let mut heard = start;
    let mut looked = start;
    let mut stdout = Stdout::default();
    let mut stderr = Vec::new();
    // The result of the program, and when it was seen.
    let mut ended = None;
    let mut open = true;
    loop {
        if open {
            match chunks.recv_timeout(STEP) {
                Ok(chunk) => {
                    match chunk {
                        Chunk::Out(bytes) => stdout.add(&bytes, on_line)?,
                        Chunk::Err(bytes) => keep_end(&mut stderr, &bytes),
                    }
                    heard = Instant::now();
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => open = false,
            }
        } else {
            std::thread::sleep(STEP);
        }
        if ended.is_none() {
            ended = group.try_wait()?.map(|status| (status, Instant::now()));
        }
        match ended {
            // A program that left the group can keep the output open: give up when nothing has come
            // for a while, counted after `on_line` so that a slow one loses nothing, or when the
            // time is over, if it goes on writing.
            Some((status, at))
                if !open || at.max(heard).elapsed() > GRACE || start.elapsed() > limits.total =>
            {
                let stdout = stdout.finish(on_line);
                let stderr = text(stderr);
                let by = |signal: Signal| status.signal() == Some(signal.as_raw());
                return if status.success() {
                    Ok(Output { stdout, stderr })
                } else if stopping(cancelled) {
                    // It was told to end like the server, so this is no answer of the program.
                    Err(ProcessError::Cancelled)
                } else if by(Signal::KILL) || by(Signal::TERM) {
                    Err(ProcessError::Killed)
                } else {
                    Err(ProcessError::Failed { code: status.code(), stderr })
                };
            }
            // It has ended: its result counts, and it cannot be cancelled or time out any more.
            Some(_) => {}
            None if cancelled() => return Err(ProcessError::Cancelled),
            None if start.elapsed() > limits.total || heard.elapsed() > limits.silence => {
                return Err(ProcessError::TimedOut);
            }
            // Not for every chunk of a program that writes much.
            None if looked.elapsed() >= STEP => {
                if let Some(left) = memory.short() {
                    return Err(ProcessError::Memory(left));
                }
                looked = Instant::now();
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::set_memory;
    use rustix::process::{kill_process, test_kill_process};
    use std::panic::AssertUnwindSafe;
    use std::sync::atomic::{AtomicBool, Ordering};

    const LIMITS: Limits =
        Limits { total: Duration::from_secs(20), silence: Duration::from_secs(20) };

    /// On a machine that does not say how much memory is left.
    fn run(
        command: Command,
        limits: Limits,
        cancelled: Cancelled,
        on_line: &mut dyn FnMut(&str),
    ) -> Result<Output, ProcessError> {
        super::run(command, limits, &Memory::at(Path::new("/not/there")), cancelled, on_line)
    }

    fn sh(script: &str) -> Command {
        sh_in(&std::env::temp_dir(), script)
    }

    fn sh_in(folder: &Path, script: &str) -> Command {
        let mut c = command(Path::new("/bin/sh"), folder);
        c.args(["-c", script]);
        c
    }

    /// The number of a process that a script wrote to a file, once it is complete.
    fn number(file: &Path) -> Option<Pid> {
        let text = std::fs::read_to_string(file).ok()?;
        text.strip_suffix('\n')?.parse().ok().and_then(Pid::from_raw)
    }

    fn running(pid: Pid) -> bool {
        // In a container nobody may collect an ended process. It stays as a zombie.
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", pid.as_raw_nonzero()));
        let zombie =
            stat.is_ok_and(|s| s.rsplit_once(") ").is_some_and(|(_, rest)| rest.starts_with('Z')));
        !zombie && test_kill_process(pid).is_ok()
    }

    fn assert_gone(file: &Path) {
        let pid = number(file).expect("the script wrote the number");
        let start = Instant::now();
        while running(pid) {
            if start.elapsed() > Duration::from_secs(20) {
                let _ = kill_process(pid, Signal::KILL);
                panic!("the background process is still there");
            }
            std::thread::sleep(STEP);
        }
    }

    const LEAVE_ONE: &str = "sleep 60 >/dev/null 2>&1 & echo $! > pid";

    #[test]
    fn lines_arrive_and_output_is_kept() {
        let mut lines = Vec::new();
        let out = run(sh("echo one; echo two; echo bad >&2"), LIMITS, &|| false, &mut |l| {
            lines.push(l.to_owned());
        })
        .unwrap();
        assert_eq!(lines, ["one", "two"]);
        assert_eq!((out.stdout.as_str(), out.stderr.as_str()), ("one\ntwo\n", "bad\n"));
    }

    #[test]
    fn failures_carry_the_reason() {
        let e = run(sh("echo broken >&2; exit 3"), LIMITS, &|| false, &mut |_| {}).unwrap_err();
        assert!(
            matches!(e, ProcessError::Failed { code: Some(3), ref stderr } if stderr == "broken\n")
        );
    }

    #[test]
    fn a_program_that_was_killed_is_told_from_one_that_crashed() {
        let end = |signal| {
            let script = format!("echo why >&2; kill -{signal} $$");
            run(sh(&script), LIMITS, &|| false, &mut |_| {}).unwrap_err()
        };
        assert!(matches!(end("KILL"), ProcessError::Killed));
        assert!(matches!(end("SEGV"), ProcessError::Failed { code: None, .. }));
    }

    /// systemd ends the tools and the server with the same signal. The server may notice it later.
    #[test]
    fn a_program_ended_by_a_shutdown_was_cancelled() {
        let end = |script: &str, cancelled: Cancelled| {
            run(sh(script), LIMITS, cancelled, &mut |_| {}).unwrap_err()
        };
        // FFmpeg catches the signal and ends with a status of its own.
        let catches = "trap 'echo stopped >&2; exit 255' TERM; kill -TERM $$; sleep 1";
        let start = Instant::now();
        let soon = || start.elapsed() > Duration::from_millis(250);
        assert!(matches!(end(catches, &soon), ProcessError::Cancelled));
        assert!(matches!(end(catches, &|| false), ProcessError::Failed { code: Some(255), .. }));
        let start = Instant::now();
        let soon = || start.elapsed() > Duration::from_millis(250);
        assert!(matches!(end("kill -KILL $$", &soon), ProcessError::Cancelled));
        let start = Instant::now();
        let soon = || start.elapsed() > Duration::from_millis(250);
        assert!(matches!(end("kill -TERM $$", &soon), ProcessError::Cancelled));
        // `earlyoom` sends this signal when there is little memory.
        assert!(matches!(end("kill -TERM $$", &|| false), ProcessError::Killed));
    }

    #[test]
    fn programs_step_back() {
        let mut seen = false;
        // The first line arrives after `step_back`.
        run(sh("echo $$; sleep 0.2"), LIMITS, &|| false, &mut |line| {
            let pid = Pid::from_raw(line.parse().unwrap());
            assert_eq!(rustix::process::getpriority_process(pid).unwrap(), 19);
            #[cfg(target_os = "linux")]
            {
                let score = std::fs::read_to_string(format!("/proc/{line}/oom_score_adj"));
                assert_eq!(score.unwrap().trim(), "1000");
            }
            seen = true;
        })
        .unwrap();
        assert!(seen);
    }

    /// The script takes the memory away by writing the file that tells how much is left.
    #[test]
    fn a_program_ends_before_it_takes_the_last_memory() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let memory = set_memory(root, 1000);
        let run =
            |script: &str| super::run(sh_in(root, script), LIMITS, &memory, &|| false, &mut |_| {});
        run("echo ran > ran").unwrap();
        std::fs::remove_file(root.join("ran")).unwrap();
        let start = Instant::now();
        // It also writes all the time, which must not keep anybody from looking.
        let script = format!(
            "{LEAVE_ONE}; echo 'MemAvailable: 40960 kB' > proc/meminfo; while :; do echo x; done"
        );
        let e = run(&script).unwrap_err();
        assert!(matches!(e, ProcessError::Memory(left) if left == 40 << 20), "{e:?}");
        assert_eq!(e.to_string(), "only 40 MB were left, and the radio needs 64 MB");
        assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
        assert_gone(&root.join("pid"));
        // Nor does another one start.
        assert!(matches!(run("echo ran > ran"), Err(ProcessError::Memory(_))));
        assert!(!root.join("ran").exists());
    }

    #[test]
    fn the_whole_group_ends() {
        let start = Instant::now();
        // The background process keeps the output open.
        let script = "sleep 60 & sleep 60";
        let e =
            run(sh(script), LIMITS, &|| start.elapsed() > Duration::from_millis(300), &mut |_| {});
        assert!(matches!(e, Err(ProcessError::Cancelled)));
        run(sh("sleep 60 & echo done"), LIMITS, &|| false, &mut |_| {}).unwrap();
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn silence_and_total_time_are_limited() {
        let short = Duration::from_millis(400);
        let quiet = Limits { silence: short, ..LIMITS };
        assert!(matches!(
            run(sh("sleep 60"), quiet, &|| false, &mut |_| {}),
            Err(ProcessError::TimedOut)
        ));
        let brief = Limits { total: short, ..LIMITS };
        let busy = "while :; do echo x; sleep 0.05; done";
        assert!(matches!(
            run(sh(busy), brief, &|| false, &mut |_| {}),
            Err(ProcessError::TimedOut)
        ));
    }

    #[test]
    fn the_environment_of_the_server_stays_private() {
        let out = run(sh("env"), LIMITS, &|| false, &mut |_| {}).unwrap().stdout;
        assert!(!out.contains("CARGO"), "{out}");
        assert!(out.contains("HOME="));
    }

    #[test]
    fn nothing_starts_after_cancelling() {
        let folder = tempfile::tempdir().unwrap();
        let e = run(sh_in(folder.path(), "echo > ran"), LIMITS, &|| true, &mut |_| {});
        assert!(matches!(e, Err(ProcessError::Cancelled)), "{e:?}");
        assert!(!folder.path().join("ran").exists());
    }

    #[test]
    fn cancelling_ends_background_processes() {
        let folder = tempfile::tempdir().unwrap();
        let pid = folder.path().join("pid");
        let script = format!("{LEAVE_ONE}; sleep 60");
        let e = run(sh_in(folder.path(), &script), LIMITS, &|| number(&pid).is_some(), &mut |_| {});
        assert!(matches!(e, Err(ProcessError::Cancelled)));
        assert_gone(&pid);
    }

    #[test]
    fn nothing_stays_if_the_program_ends_just_before_cancelling() {
        let folder = tempfile::tempdir().unwrap();
        let (go, pid) = (folder.path().join("go"), folder.path().join("pid"));
        let script = format!("while [ ! -e go ]; do sleep 0.05; done; {LEAVE_ONE}");
        // The program is still there when `run` looks, and ends while `cancelled` answers. Asked
        // before the start, it says no: otherwise there would be no program.
        let started = AtomicBool::new(false);
        let cancelled = || {
            if !started.swap(true, Ordering::SeqCst) {
                return false;
            }
            std::fs::write(&go, "").unwrap();
            while number(&pid).is_none() {
                std::thread::sleep(STEP);
            }
            std::thread::sleep(Duration::from_secs(1));
            true
        };
        let e = run(sh_in(folder.path(), &script), LIMITS, &cancelled, &mut |_| {});
        assert!(matches!(e, Err(ProcessError::Cancelled)));
        assert_gone(&pid);
    }

    #[test]
    fn nothing_stays_after_a_panic() {
        let folder = tempfile::tempdir().unwrap();
        let script = format!("{LEAVE_ONE}; echo ready");
        let program = sh_in(folder.path(), &script);
        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
            run(program, LIMITS, &|| false, &mut |_| {
                std::thread::sleep(Duration::from_secs(1));
                panic!("on purpose");
            })
        }));
        assert!(result.is_err());
        assert_gone(&folder.path().join("pid"));
    }

    #[test]
    fn progress_without_new_lines_is_not_silence() {
        let limits = Limits { total: Duration::from_secs(60), silence: Duration::from_secs(3) };
        let script = "i=0; while [ $i -lt 25 ]; do printf 'p\\r'; sleep 0.2; i=$((i+1)); done";
        let mut lines = 0;
        run(sh(script), limits, &|| false, &mut |l| {
            assert_eq!(l, "p");
            lines += 1;
        })
        .unwrap();
        assert_eq!(lines, 25);
    }

    #[test]
    fn every_kind_of_end_of_line_counts() {
        // The pauses put a border between chunks inside "\r\n" and inside a character.
        let script = r"printf 'a\r'; sleep 0.5; printf '\nb\rc\303'; sleep 0.5; printf '\251\n\nd'";
        let mut lines = Vec::new();
        let out = run(sh(script), LIMITS, &|| false, &mut |l| lines.push(l.to_owned())).unwrap();
        assert_eq!(lines, ["a", "b", "cé", "", "d"]);
        assert_eq!(out.stdout, "a\r\nb\rcé\n\nd");
    }

    #[test]
    fn too_much_output_ends_the_program() {
        let limits = Limits { total: Duration::from_secs(60), silence: Duration::from_secs(30) };
        let start = Instant::now();
        let script = "head -c 80000000 /dev/zero; sleep 60";
        let e = run(sh(script), limits, &|| false, &mut |_| {}).map(|o| o.stdout.len());
        assert!(matches!(e, Err(ProcessError::TooMuch)), "{e:?}");
        assert!(start.elapsed() < Duration::from_secs(50));
    }

    #[test]
    fn a_long_last_line_of_errors_keeps_its_end() {
        // Characters of two bytes, placed so that the cut falls inside one.
        let script = r#"echo first >&2; perl -e 'print STDERR "\xc3\xa9" x 50000, "\n"'; exit 1"#;
        let e = run(sh(script), LIMITS, &|| false, &mut |_| {}).unwrap_err();
        let ProcessError::Failed { stderr, .. } = e else { panic!("{e:?}") };
        assert!(stderr.len() > 60_000 && stderr.len() <= MAX_STDERR, "{}", stderr.len());
        assert!(stderr.starts_with('é') && stderr.ends_with("é\n"));
    }

    #[test]
    fn a_program_that_left_the_group_does_not_hide_success() {
        // Perl is on macOS and on Debian and Ubuntu; macOS has no `setsid` command.
        let script = r#"perl -MPOSIX -e 'POSIX::setsid(); open F, ">pid"; print F "$$\n"; close F;
            sleep 60' &
            while [ ! -s pid ]; do sleep 0.05; done; echo done"#;
        let folder = tempfile::tempdir().unwrap();
        let limits = Limits { total: Duration::from_secs(30), silence: Duration::from_secs(30) };
        let result = run(sh_in(folder.path(), script), limits, &|| false, &mut |_| {});
        if let Some(pid) = number(&folder.path().join("pid")) {
            let _ = kill_process(pid, Signal::KILL);
        }
        assert_eq!(result.unwrap().stdout, "done\n");
    }

    #[test]
    fn a_slow_reader_loses_nothing() {
        // The program ends while its lines wait. Handling them takes longer than the grace.
        let script = "echo a; sleep 0.2; echo b; sleep 0.2; echo c";
        let mut lines = Vec::new();
        let out = run(sh(script), LIMITS, &|| false, &mut |l| {
            std::thread::sleep(GRACE + STEP);
            lines.push(l.to_owned());
        })
        .unwrap();
        assert_eq!(lines, ["a", "b", "c"]);
        assert_eq!(out.stdout, "a\nb\nc\n");
    }

    #[test]
    fn a_program_that_left_the_group_cannot_write_for_ever() {
        // It writes for 20 seconds, always sooner than the grace.
        let script = r#"perl -MPOSIX -e 'POSIX::setsid(); $| = 1;
            open F, ">pid"; print F "$$\n"; close F;
            for (1..100) { print "x\n"; select undef, undef, undef, 0.2 }' &
            while [ ! -s pid ]; do sleep 0.05; done; echo done"#;
        let folder = tempfile::tempdir().unwrap();
        let limits = Limits { total: Duration::from_secs(4), silence: Duration::from_secs(30) };
        let start = Instant::now();
        let result = run(sh_in(folder.path(), script), limits, &|| false, &mut |_| {});
        let took = start.elapsed();
        if let Some(pid) = number(&folder.path().join("pid")) {
            let _ = kill_process(pid, Signal::KILL);
        }
        assert!(result.unwrap().stdout.contains("done\n"));
        assert!(took < Duration::from_secs(15), "{took:?}");
    }
}

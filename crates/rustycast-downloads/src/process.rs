//! Runs programs with limits, so that they can never hold up or outlive the server.

use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process_group, setpriority_process};

const STEP: Duration = Duration::from_millis(100);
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
    #[error("cancelled")]
    Cancelled,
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
struct Group(Child);

impl Group {
    fn pid(&self) -> Option<Pid> {
        i32::try_from(self.0.id()).ok().and_then(Pid::from_raw)
    }

    fn end(&self) {
        if let Some(pid) = self.pid() {
            let _ = kill_process_group(pid, Signal::KILL);
        }
    }

    /// Music comes first. Failures do not matter: some containers forbid it.
    fn step_back(&self) {
        let _ = setpriority_process(self.pid(), 19);
        #[cfg(target_os = "linux")]
        let _ = std::fs::write(format!("/proc/{}/oom_score_adj", self.0.id()), "1000");
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        // After the end, the number may already belong to another program.
        if matches!(self.0.try_wait(), Ok(None)) {
            self.end();
            let _ = self.0.wait();
        }
    }
}

enum Line {
    Out(String),
    Err(String),
}

fn read(from: impl Read + Send + 'static, to: SyncSender<Line>, wrap: fn(String) -> Line) {
    std::thread::spawn(move || {
        let mut from = BufReader::new(from);
        let mut line = Vec::new();
        while from.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            if to.send(wrap(String::from_utf8_lossy(&line).into_owned())).is_err() {
                return;
            }
            line.clear();
        }
    });
}

fn spawn(command: &mut Command) -> Result<Child, ProcessError> {
    // Another thread that starts a program right now can hold a file open that was just written.
    for _ in 0..20 {
        match command.spawn() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(STEP)
            }
            other => return other.map_err(ProcessError::Start),
        }
    }
    command.spawn().map_err(ProcessError::Start)
}

/// Waits for the end. `on_line` receives each line of the standard output without its end.
pub fn run(
    mut command: Command,
    limits: Limits,
    cancelled: Cancelled,
    on_line: &mut dyn FnMut(&str),
) -> Result<Output, ProcessError> {
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0);
    let mut group = Group(spawn(&mut command)?);
    group.step_back();
    let (to, lines) = sync_channel(256);
    read(group.0.stdout.take().expect("piped"), to.clone(), Line::Out);
    read(group.0.stderr.take().expect("piped"), to, Line::Err);

    let start = Instant::now();
    let mut heard = start;
    let mut output = Output::default();
    let mut status = None;
    let mut open = true;
    loop {
        if open {
            match lines.recv_timeout(STEP) {
                Ok(line) => {
                    heard = Instant::now();
                    match line {
                        Line::Out(l) => {
                            on_line(l.trim_end_matches(['\r', '\n']));
                            if output.stdout.len() + l.len() <= MAX_STDOUT {
                                output.stdout.push_str(&l);
                            }
                        }
                        Line::Err(l) => {
                            output.stderr.push_str(&l);
                            while output.stderr.len() > MAX_STDERR {
                                let end =
                                    output.stderr.find('\n').map_or(output.stderr.len(), |i| i + 1);
                                output.stderr.drain(..end);
                            }
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => open = false,
            }
        } else {
            std::thread::sleep(STEP);
        }
        if status.is_none() {
            status = group.0.try_wait().map_err(ProcessError::Start)?;
            if status.is_some() {
                // Whatever it left running would keep the output open.
                group.end();
            }
        }
        match status {
            Some(s) if !open => {
                return if s.success() {
                    Ok(output)
                } else {
                    Err(ProcessError::Failed { code: s.code(), stderr: output.stderr })
                };
            }
            _ if cancelled() => return Err(ProcessError::Cancelled),
            _ if start.elapsed() > limits.total || heard.elapsed() > limits.silence => {
                return Err(ProcessError::TimedOut);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits =
        Limits { total: Duration::from_secs(20), silence: Duration::from_secs(20) };

    fn sh(script: &str) -> Command {
        let mut c = command(Path::new("/bin/sh"), &std::env::temp_dir());
        c.args(["-c", script]);
        c
    }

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
}

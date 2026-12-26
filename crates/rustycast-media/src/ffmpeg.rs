//! Optional fallback for formats that have no Rust decoder.

use std::io::Read;
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};

use rustycast_dsp::SAMPLE_RATE_HZ;

pub fn ffmpeg_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        Command::new("ffmpeg")
            .arg("-version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

pub(crate) struct FfmpegDecoder {
    child: Arc<Mutex<Child>>,
    stdout: ChildStdout,
    /// Bytes of an incomplete frame from the previous read.
    partial: Vec<u8>,
}

impl FfmpegDecoder {
    pub fn open(path: &Path) -> std::io::Result<Self> {
        // The explicit protocol keeps unusual file names from being read as options or URLs.
        let mut input = std::ffi::OsString::from("file:");
        input.push(path);
        let mut child = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-protocol_whitelist", "file,pipe", "-i"])
            .arg(input)
            .args(["-map", "0:a:0", "-vn", "-sn", "-dn", "-ac", "2", "-ar"])
            .arg(SAMPLE_RATE_HZ.to_string())
            .args(["-f", "f32le", "pipe:1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdout = child.stdout.take().expect("stdout is piped");
        Ok(Self { child: Arc::new(Mutex::new(child)), stdout, partial: Vec::new() })
    }

    pub fn child(&self) -> Arc<Mutex<Child>> {
        self.child.clone()
    }

    /// Appends 48 kHz stereo audio. Returns false at the end.
    pub fn read(&mut self, out: &mut Vec<f32>) -> std::io::Result<bool> {
        let mut buf = [0u8; 16 * 1024];
        let n = self.stdout.read(&mut buf)?;
        if n == 0 {
            return Ok(false);
        }
        self.partial.extend_from_slice(&buf[..n]);
        let whole = self.partial.len() / 8 * 8;
        out.extend(
            self.partial[..whole]
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
        );
        self.partial.drain(..whole);
        Ok(true)
    }
}

impl Drop for FfmpegDecoder {
    fn drop(&mut self) {
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        let _ = child.kill();
        let _ = child.wait();
    }
}

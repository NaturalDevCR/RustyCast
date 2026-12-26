//! HTTP Live Streaming with MP3 segments ("Packed Audio" in RFC 8216, section 3.4).

use std::collections::VecDeque;
use std::fmt::Write;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use bytes::Bytes;

use crate::{Packet, frames_to_secs, lock, secs_to_frames};

const SEGMENT_SECS: f64 = 4.0;
/// Segments listed in the playlist.
const WINDOW: usize = 6;
/// Older segments stay available for players that lag behind.
const KEPT: usize = WINDOW + 4;

struct Segment {
    sequence: u64,
    frames: u64,
    /// Milliseconds since the epoch.
    started_at: u64,
    data: Bytes,
}

struct State {
    segments: VecDeque<Segment>,
    next_sequence: u64,
    open: Vec<u8>,
    open_frames: u64,
    open_since: u64,
    total_frames: u64,
}

pub struct HlsSegmenter {
    state: Mutex<State>,
    target: u64,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

impl Default for HlsSegmenter {
    fn default() -> Self {
        Self::new()
    }
}

impl HlsSegmenter {
    pub fn new() -> Self {
        // Players get confused when numbers go backwards, so a restarted station continues with
        // higher ones than before.
        let next_sequence = now_ms() / (SEGMENT_SECS * 1000.0) as u64;
        Self {
            state: Mutex::new(State {
                segments: VecDeque::new(),
                next_sequence,
                open: Vec::new(),
                open_frames: 0,
                open_since: 0,
                total_frames: 0,
            }),
            target: secs_to_frames(SEGMENT_SECS),
        }
    }

    pub fn push(&self, packet: &Packet) {
        let mut state = lock(&self.state);
        let s = &mut *state;
        if s.open.is_empty() {
            s.open_since = now_ms();
            // Offset the clock so that it does not start at zero, which some players mistrust.
            write_timestamp(&mut s.open, (s.total_frames * 90_000 / 48_000 + 900_000) % (1 << 33));
        }
        s.open.extend_from_slice(&packet.data);
        s.open_frames += packet.frames as u64;
        s.total_frames += packet.frames as u64;
        if s.open_frames >= self.target {
            let data = Bytes::from(std::mem::take(&mut s.open));
            s.open.reserve(data.len() + 1024);
            s.segments.push_back(Segment {
                sequence: s.next_sequence,
                frames: std::mem::take(&mut s.open_frames),
                started_at: s.open_since,
                data,
            });
            s.next_sequence += 1;
            if s.segments.len() > KEPT {
                s.segments.pop_front();
            }
        }
    }

    /// The media playlist, or `None` while there is too little audio to start with.
    /// `query` is appended to every segment address, for example `?token=...`.
    pub fn playlist(&self, query: &str) -> Option<String> {
        let state = lock(&self.state);
        let listed = state.segments.iter().skip(state.segments.len().saturating_sub(WINDOW));
        let first = listed.clone().next()?;
        if state.segments.len() < 2 {
            return None;
        }
        let mut text = format!(
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:{}\n#EXT-X-MEDIA-SEQUENCE:{}\n",
            SEGMENT_SECS.ceil() as u64,
            first.sequence
        );
        for segment in listed {
            let _ = write!(
                text,
                "#EXT-X-PROGRAM-DATE-TIME:{}\n#EXTINF:{:.3},\n{}.mp3{query}\n",
                iso_time(segment.started_at),
                frames_to_secs(segment.frames),
                segment.sequence
            );
        }
        Some(text)
    }

    pub fn segment(&self, sequence: u64) -> Option<Bytes> {
        lock(&self.state).segments.iter().find(|s| s.sequence == sequence).map(|s| s.data.clone())
    }
}

/// Every packed audio segment starts with an ID3 tag holding its 90 kHz timestamp.
fn write_timestamp(out: &mut Vec<u8>, timestamp: u64) {
    const OWNER: &[u8] = b"com.apple.streaming.transportStreamTimestamp\0";
    let body = OWNER.len() as u8 + 8;
    out.extend(b"ID3\x04\x00\x00");
    // Both sizes stay below 128, where syncsafe and plain numbers are the same.
    out.extend([0, 0, 0, body + 10]);
    out.extend(b"PRIV");
    out.extend([0, 0, 0, body, 0, 0]);
    out.extend(OWNER);
    out.extend(timestamp.to_be_bytes());
}

fn iso_time(ms: u64) -> String {
    let (days, day_ms) = ((ms / 86_400_000) as i64, ms % 86_400_000);
    // Days to civil date, using years that start in March.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let (s, milli) = (day_ms / 1000, day_ms % 1000);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{milli:03}Z",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(iso_time(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_time(951_827_696_789), "2000-02-29T12:34:56.789Z");
        assert_eq!(iso_time(1_798_761_599_001), "2026-12-31T23:59:59.001Z");
    }

    #[test]
    fn segments_have_timestamps_and_a_sliding_window() {
        let hls = HlsSegmenter::new();
        let packet = Packet { data: Bytes::from_static(&[1; 576]), frames: 1152 };
        assert_eq!(hls.playlist(""), None);
        for _ in 0..167 * 12 {
            hls.push(&packet);
        }
        let text = hls.playlist("?token=x").unwrap();
        assert_eq!(text.matches("#EXTINF:4.008,").count(), WINDOW);
        assert!(text.contains("#EXT-X-TARGETDURATION:4\n"));
        let first: u64 =
            text.split("MEDIA-SEQUENCE:").nth(1).unwrap().lines().next().unwrap().parse().unwrap();
        assert!(text.contains(&format!("\n{first}.mp3?token=x\n")));
        assert!(hls.segment(first - 4).is_some(), "late players still find older segments");
        assert!(hls.segment(first - 5).is_none());

        let stamp = |seq| {
            let data = hls.segment(seq).unwrap();
            assert_eq!(&data[..3], b"ID3");
            assert_eq!(data.len(), 73 + 167 * 576);
            u64::from_be_bytes(data[65..73].try_into().unwrap())
        };
        assert_eq!(stamp(first + 1) - stamp(first), 167 * 1152 * 90_000 / 48_000);
    }
}

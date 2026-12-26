//! Acoustic fingerprints (Chromaprint) and a search for recordings that sound the same.

use std::collections::HashMap;

use rusty_chromaprint::{Configuration, Fingerprinter};
use rustycast_dsp::SAMPLE_RATE_HZ;

/// The first two minutes are plenty to recognize a recording.
const MAX_FRAMES: usize = 120 * SAMPLE_RATE_HZ as usize;
/// Leading silence differs between copies and is left out.
const SILENCE: f32 = 0.003;

pub(crate) struct FingerprintBuilder {
    printer: Fingerprinter,
    samples: Vec<i16>,
    frames: usize,
}

impl FingerprintBuilder {
    pub fn new() -> Self {
        let mut printer = Fingerprinter::new(&Configuration::preset_test2());
        printer.start(SAMPLE_RATE_HZ, 2).expect("48 kHz stereo is supported");
        Self { printer, samples: Vec::new(), frames: 0 }
    }

    pub fn add(&mut self, audio: &[f32]) {
        if self.frames >= MAX_FRAMES {
            return;
        }
        let audio = if self.frames == 0 {
            match audio.iter().position(|x| x.abs() > SILENCE) {
                Some(i) => &audio[i / 2 * 2..],
                None => return,
            }
        } else {
            audio
        };
        let audio = &audio[..audio.len().min((MAX_FRAMES - self.frames) * 2)];
        self.samples.clear();
        self.samples.extend(audio.iter().map(|x| (x * 32767.0) as i16));
        self.printer.consume(&self.samples);
        self.frames += audio.len() / 2;
    }

    pub fn finish(mut self) -> Vec<u32> {
        self.printer.finish();
        self.printer.fingerprint().to_vec()
    }
}

/// How much two fingerprints agree, from 0 (unrelated) to 1 (identical). Small shifts are allowed.
pub fn similarity(a: &[u32], b: &[u32]) -> f32 {
    const MAX_SHIFT: usize = 24;
    let compare = |a: &[u32], b: &[u32]| {
        let n = a.len().min(b.len());
        if n < 40 || n * 10 < a.len().max(b.len()) * 7 {
            return 0.0;
        }
        let wrong: u32 = a.iter().zip(b).map(|(x, y)| (x ^ y).count_ones()).sum();
        // Unrelated audio differs in half of the bits.
        (1.0 - wrong as f32 / (n as f32 * 16.0)).max(0.0)
    };
    (0..=MAX_SHIFT)
        .flat_map(|s| {
            [compare(a.get(s..).unwrap_or(&[]), b), compare(a, b.get(s..).unwrap_or(&[]))]
        })
        .fold(0.0, f32::max)
}

/// Finds recordings worth comparing, without comparing every pair.
///
/// Keeps about 1 KB per track, so that large libraries fit into small machines. The complete
/// fingerprints stay in the database.
#[derive(Default)]
pub struct FingerprintIndex {
    /// Sampled items and the track they belong to. Sorted up to `sorted`.
    items: Vec<(u32, u32)>,
    sorted: usize,
}

impl FingerprintIndex {
    /// Similarity from which two files count as the same recording.
    pub const SAME: f32 = 0.75;
    const COMMON_ITEMS: usize = 3;

    /// One item in eight, always the same ones, without the noisy lower bits.
    fn keys(print: &[u32]) -> Vec<u32> {
        let mut keys: Vec<u32> = print
            .iter()
            .map(|x| x >> 8)
            .filter(|k| k.wrapping_mul(0x9E37_79B1) >> 29 == 0)
            .collect();
        keys.sort_unstable();
        keys.dedup();
        keys
    }

    /// Tracks that may sound like `print`. Confirm them with [`similarity`].
    pub fn candidates(&self, print: &[u32]) -> Vec<i64> {
        let mut hits: HashMap<u32, usize> = HashMap::new();
        let (sorted, tail) = self.items.split_at(self.sorted);
        for key in Self::keys(print) {
            let from = sorted.partition_point(|i| i.0 < key);
            let known = sorted[from..].iter().take_while(|i| i.0 == key);
            let mut tracks: Vec<u32> =
                known.chain(tail.iter().filter(|i| i.0 == key)).map(|i| i.1).collect();
            // Items found everywhere, such as silence, say nothing.
            if tracks.len() < 500 {
                tracks.dedup();
                tracks.into_iter().for_each(|t| *hits.entry(t).or_default() += 1);
            }
        }
        hits.into_iter().filter(|h| h.1 >= Self::COMMON_ITEMS).map(|h| h.0 as i64).collect()
    }

    pub fn add(&mut self, track: i64, print: &[u32]) {
        self.items.extend(Self::keys(print).into_iter().map(|k| (k, track as u32)));
        if self.items.len() - self.sorted > 20_000 {
            self.items.sort_unstable();
            self.sorted = self.items.len();
        }
    }
}

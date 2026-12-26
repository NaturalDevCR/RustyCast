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

/// Finds similar recordings without comparing every pair.
#[derive(Default)]
pub struct FingerprintIndex {
    prints: Vec<(i64, Vec<u32>)>,
    /// Fingerprint items, without their noisy lower bits, and the entries that contain them.
    items: HashMap<u32, Vec<u32>>,
}

impl FingerprintIndex {
    /// Similarity from which two files count as the same recording.
    pub const SAME: f32 = 0.75;
    const COMMON_ITEMS: u32 = 8;

    fn keys(print: &[u32]) -> Vec<u32> {
        let mut keys: Vec<u32> = print.iter().map(|x| x >> 8).collect();
        keys.sort_unstable();
        keys.dedup();
        keys
    }

    /// Returns the known entries that sound like `print`.
    pub fn find(&self, print: &[u32]) -> Vec<(i64, f32)> {
        let mut hits: HashMap<u32, u32> = HashMap::new();
        for key in Self::keys(print) {
            // Items found everywhere, such as silence, say nothing.
            if let Some(entries) = self.items.get(&key).filter(|e| e.len() < 500) {
                entries.iter().for_each(|e| *hits.entry(*e).or_default() += 1);
            }
        }
        let mut found: Vec<(i64, f32)> = hits
            .into_iter()
            .filter(|(_, n)| *n >= Self::COMMON_ITEMS)
            .map(|(e, _)| &self.prints[e as usize])
            .map(|(id, other)| (*id, similarity(print, other)))
            .filter(|(_, s)| *s >= Self::SAME)
            .collect();
        found.sort_by(|a, b| b.1.total_cmp(&a.1));
        found
    }

    pub fn add(&mut self, id: i64, print: Vec<u32>) {
        let entry = self.prints.len() as u32;
        for key in Self::keys(&print) {
            self.items.entry(key).or_default().push(entry);
        }
        self.prints.push((id, print));
    }
}

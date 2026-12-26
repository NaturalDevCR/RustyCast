use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Indexing, Resampler as _};
use rustycast_dsp::SAMPLE_RATE_HZ;

const CHUNK_FRAMES: usize = 1024;

/// Converts interleaved stereo audio of any rate to 48 kHz, without adding delay.
pub(crate) struct Resampler {
    inner: Fft<f32>,
    pending: Vec<f32>,
    output: Vec<f32>,
    /// Start-up frames of the filter that still have to be dropped.
    skip: usize,
    frames_in: u64,
    frames_out: u64,
    ratio: f64,
}

impl Resampler {
    /// Returns `None` when no conversion is necessary.
    pub fn new(rate: u32) -> Result<Option<Self>, String> {
        if rate == SAMPLE_RATE_HZ {
            return Ok(None);
        }
        let inner = Fft::<f32>::new(
            rate as usize,
            SAMPLE_RATE_HZ as usize,
            CHUNK_FRAMES,
            2,
            FixedSync::Input,
        )
        .map_err(|e| e.to_string())?;
        Ok(Some(Self {
            skip: inner.output_delay(),
            output: vec![0.0; inner.output_frames_max() * 2],
            pending: Vec::with_capacity(CHUNK_FRAMES * 8),
            frames_in: 0,
            frames_out: 0,
            ratio: SAMPLE_RATE_HZ as f64 / rate as f64,
            inner,
        }))
    }

    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) -> Result<(), String> {
        self.frames_in += input.len() as u64 / 2;
        self.pending.extend_from_slice(input);
        let mut used = 0;
        while (self.pending.len() - used) / 2 >= self.inner.input_frames_next() {
            used += self.run(used, None, out, u64::MAX)? * 2;
        }
        self.pending.drain(..used);
        Ok(())
    }

    /// Flushes what is left, so that the total length matches the input exactly.
    pub fn finish(&mut self, out: &mut Vec<f32>) -> Result<(), String> {
        let expected = (self.frames_in as f64 * self.ratio).round() as u64;
        while self.frames_out < expected {
            let left = self.pending.len() / 2;
            let before = self.frames_out;
            self.run(0, Some(left), out, expected)?;
            self.pending.clear();
            if self.frames_out == before && self.skip == 0 {
                break;
            }
        }
        Ok(())
    }

    fn run(
        &mut self,
        offset: usize,
        partial: Option<usize>,
        out: &mut Vec<f32>,
        limit: u64,
    ) -> Result<usize, String> {
        let input = &self.pending[offset..];
        let source = InterleavedSlice::new(input, 2, input.len() / 2).map_err(|e| e.to_string())?;
        let capacity = self.output.len() / 2;
        let mut sink =
            InterleavedSlice::new_mut(&mut self.output, 2, capacity).map_err(|e| e.to_string())?;
        let indexing = partial.map(|n| Indexing::new().partial_len(n));
        let (consumed, produced) = self
            .inner
            .process_into_buffer(&source, &mut sink, indexing.as_ref())
            .map_err(|e| e.to_string())?;

        let skipped = self.skip.min(produced);
        self.skip -= skipped;
        let usable = ((produced - skipped) as u64).min(limit - self.frames_out) as usize;
        out.extend_from_slice(&self.output[skipped * 2..(skipped + usable) * 2]);
        self.frames_out += usable as u64;
        Ok(consumed)
    }
}

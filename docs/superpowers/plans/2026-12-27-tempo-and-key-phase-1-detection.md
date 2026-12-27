# Tempo y tonalidad, fase 1: plan de implementación

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Objetivo:** cada canción tiene BPM y tonalidad Camelot, que se ven, se filtran y se corrigen en el panel.

**Arquitectura:** `rustycast-media` detecta con `stratum-dsp` detrás de un módulo propio (`rhythm.rs`) y representa las tonalidades (`key.rs`). `rustycast-store` guarda por separado el valor manual, el de la etiqueta y el detectado (`v6.sql`). Los hilos de análisis del servidor completan la biblioteca existente cuando no hay canciones nuevas.

**Tecnología:** Rust 2024, `stratum-dsp` 2.2.0, SQLite, axum, utoipa, Svelte 5, Playwright.

**Especificación:** [2026-12-27-tempo-and-key-design.md](../specs/2026-12-27-tempo-and-key-design.md)

## Restricciones globales

- `stratum-dsp = "=2.2.0"`, sin funciones opcionales. Solo `rhythm.rs` lo menciona.
- Ninguna dependencia GPL. `cargo deny check` pasa sin excepciones nuevas.
- Se analizan audios de 30 segundos a 10 minutos.
- BPM válido: de 20 a 300, con dos decimales como máximo.
- Prioridad: manual, etiqueta, detectado. BPM y tonalidad se resuelven por separado.
- Un fallo del detector nunca marca una canción como fallida.
- Nada escribe BPM ni tonalidad en los archivos del usuario.
- `rustycast-engine`, `rustycast-scheduler` y `rustycast-dsp` no cambian.
- Comentarios y mensajes del código en inglés. Textos del panel en inglés y español, en `web/src/lib/texts.ts`.
- `unsafe_code` está prohibido. `clippy` corre con `-D warnings`.
- La música del usuario y su lista de referencia no entran en el repositorio.
- Los commits terminan con `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`.
- **Migración:** aquí se llama `v6.sql`. El trabajo de dividir y renombrar quiere el mismo número. Antes de integrar, si `main` ya tiene `v6.sql`, esta pasa al siguiente número libre, también en `db.rs` y en la prueba de la versión 5. Una migración integrada nunca cambia.

## Archivos

| Archivo | Tarea | Contenido |
|---|---|---|
| `crates/rustycast-media/src/key.rs` | 1 | Tipo `MusicalKey` |
| `crates/rustycast-media/src/rhythm.rs` | 2 | Detector |
| `crates/rustycast-media/src/resample.rs`, `decode.rs` | 2 | Frecuencia de destino libre |
| `crates/rustycast-media/examples/rhythm.rs` | 3 | Medición |
| `crates/rustycast-media/src/analyze.rs`, `tags.rs` | 4 | Una sola pasada, etiquetas |
| `crates/rustycast-store/src/v6.sql`, `db.rs`, `library.rs` | 5 | Datos y consultas |
| `crates/rustycast-server/src/library/analyze.rs`, `scan.rs` | 6 | Biblioteca existente |
| `crates/rustycast-server/src/http/api/library.rs` | 7 | API |
| `web/src/lib/keys.ts`, `web/src/pages/TrackFilters.svelte`, `TrackRhythm.svelte` | 8 | Panel |
| `docs/library.md`, `THIRD-PARTY-LICENSES.txt` | 9 | Documentación |

Antes de empezar, un worktree propio, porque otro trabajo usa este checkout. No tocar los documentos `split-*`, que son suyos.

```bash
cd ~/Dev/RustyCast
git worktree add .claude/worktrees/tempo -b feat/tempo-and-key main
mv docs/superpowers/specs/2026-12-27-tempo-and-key-design.md .claude/worktrees/tempo/docs/superpowers/specs/
mv docs/superpowers/plans/2026-12-27-tempo-and-key-phase-1-detection.md .claude/worktrees/tempo/docs/superpowers/plans/
cd .claude/worktrees/tempo
(cd web && pnpm install --frozen-lockfile && pnpm run build)
cargo test --workspace
git add docs/superpowers/specs/2026-12-27-tempo-and-key-design.md docs/superpowers/plans/2026-12-27-tempo-and-key-phase-1-detection.md
git commit -m "docs: design and plan for tempo and key"
```

---

### Tarea 1: tonalidades

**Files:**
- Create: `crates/rustycast-media/src/key.rs`
- Modify: `crates/rustycast-media/src/lib.rs`

**Interfaces:**
- Produces: `MusicalKey` (`Copy`, `Ord`, `Display`, `Serialize`, `Deserialize`) con `new(pitch: u8, major: bool) -> Self`, `index(self) -> u8`, `from_index(i64) -> Option<Self>`, `compatible(self) -> [Self; 4]`, `parse(&str) -> Option<Self>`.

- [ ] **Paso 1: pruebas que fallan.** Crear `key.rs` solo con las pruebas y añadir a `lib.rs` `mod key;` y `pub use key::MusicalKey;`.

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn key(text: &str) -> MusicalKey {
        MusicalKey::parse(text).unwrap_or_else(|| panic!("{text} is a key"))
    }

    #[test]
    fn the_wheel_is_complete() {
        // From 1 to 12, minor and major.
        let names = [
            "Abm", "B", "Ebm", "F#", "Bbm", "Db", "Fm", "Ab", "Cm", "Eb", "Gm", "Bb", "Dm", "F",
            "Am", "C", "Em", "G", "Bm", "D", "F#m", "A", "Dbm", "E",
        ];
        for (i, name) in names.iter().enumerate() {
            let code = format!("{}{}", i / 2 + 1, if i % 2 == 0 { 'A' } else { 'B' });
            assert_eq!(key(name).to_string(), code, "{name}");
            assert_eq!(key(&code), key(name));
            assert_eq!(key(name).index() as usize, i);
            assert_eq!(MusicalKey::from_index(i as i64), Some(key(name)));
        }
        assert_eq!((MusicalKey::from_index(-1), MusicalKey::from_index(24)), (None, None));
    }

    #[test]
    fn programs_write_keys_in_many_ways() {
        for text in ["8A", "08A", "8a", " 8A ", "1m", "Am", "A minor", "Amin", "a minor", "A Min"] {
            assert_eq!(key(text).to_string(), "8A", "{text}");
        }
        for text in ["8B", "1d", "C", "C major", "Cmaj", "CM"] {
            assert_eq!(key(text).to_string(), "8B", "{text}");
        }
        for text in ["G#m", "G♯m", "Abm", "A♭m", "A♭ minor"] {
            assert_eq!(key(text).to_string(), "1A", "{text}");
        }
        for text in ["", "0A", "13A", "8", "8C", "H", "o", "Do", "Amx", "999A", "♭"] {
            assert_eq!(MusicalKey::parse(text), None, "{text}");
        }
    }

    #[test]
    fn neighbours_on_the_wheel_are_compatible() {
        let codes = |text: &str| key(text).compatible().map(|k| k.to_string());
        assert_eq!(codes("8A"), ["8A", "7A", "9A", "8B"]);
        assert_eq!(codes("12B"), ["12B", "11B", "1B", "12A"]);
        assert_eq!(codes("1A"), ["1A", "12A", "2A", "1B"]);
    }
}
```

- [ ] **Paso 2: comprobar que fallan.** `cargo test -p rustycast-media key::` no compila: `cannot find type MusicalKey`.

- [ ] **Paso 3: implementación**, encima de las pruebas.

```rust
//! Musical keys in the notation of DJs: a number from 1 to 12 and a letter, A for minor and B for
//! major. Neighbours on this wheel sound good together.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Twice the number, counted from 0, plus one for major. This sorts as 1A, 1B, 2A and so on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct MusicalKey(u8);

impl MusicalKey {
    /// `pitch` counts semitones from C.
    pub fn new(pitch: u8, major: bool) -> Self {
        // A minor key shares its number with the major key three semitones above, and each number
        // is a fifth above the one before.
        let relative = pitch as u32 % 12 + if major { 0 } else { 3 };
        Self(((relative * 7 + 7) % 12) as u8 * 2 + major as u8)
    }

    pub fn index(self) -> u8 {
        self.0
    }

    pub fn from_index(index: i64) -> Option<Self> {
        (0..24).contains(&index).then_some(Self(index as u8))
    }

    /// The keys that mix well with this one, itself first.
    pub fn compatible(self) -> [Self; 4] {
        let (number, letter) = (self.0 / 2, self.0 % 2);
        let at = |number: u8, letter: u8| Self(number % 12 * 2 + letter);
        [self, at(number + 11, letter), at(number + 1, letter), at(number, 1 - letter)]
    }

    /// Understands `8A`, Open Key (`1m`) and names (`Am`, `G# minor`).
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let rest = text.trim_start_matches(|c: char| c.is_ascii_digit());
        if rest.len() < text.len() {
            let number: u8 = text[..text.len() - rest.len()].parse().ok()?;
            // Open Key begins at C major and A minor, which are number 8 here.
            let (first, major) = match rest {
                "A" | "a" => (0, false),
                "B" | "b" => (0, true),
                "m" | "M" => (7, false),
                "d" | "D" => (7, true),
                _ => return None,
            };
            return (1..=12)
                .contains(&number)
                .then(|| Self((number - 1 + first) % 12 * 2 + major as u8));
        }
        let mut chars = text.chars();
        let note = match chars.next()?.to_ascii_uppercase() {
            'C' => 0,
            'D' => 2,
            'E' => 4,
            'F' => 5,
            'G' => 7,
            'A' => 9,
            'B' => 11,
            _ => return None,
        };
        let rest = chars.as_str();
        let (shift, mode) = if let Some(mode) = rest.strip_prefix(['#', '♯']) {
            (1, mode)
        } else if let Some(mode) = rest.strip_prefix(['b', '♭']) {
            (11, mode)
        } else {
            (0, rest)
        };
        let major = match mode.trim() {
            "" | "M" => true,
            "m" => false,
            long => match long.to_lowercase().as_str() {
                "maj" | "major" => true,
                "min" | "minor" => false,
                _ => return None,
            },
        };
        Some(Self::new((note + shift) % 12, major))
    }
}

impl fmt::Display for MusicalKey {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}{}", self.0 / 2 + 1, if self.0 % 2 == 1 { 'B' } else { 'A' })
    }
}

impl From<MusicalKey> for String {
    fn from(key: MusicalKey) -> Self {
        key.to_string()
    }
}

impl TryFrom<String> for MusicalKey {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::parse(&text).ok_or("not a musical key")
    }
}
```

- [ ] **Paso 4: comprobar.** `cargo test -p rustycast-media key::`: 3 pruebas pasan.
- [ ] **Paso 5: commit.**

```bash
git add crates/rustycast-media/src/key.rs crates/rustycast-media/src/lib.rs
git commit -m "feat(media): musical keys in Camelot notation"
```

---

### Tarea 2: detector

**Files:**
- Create: `crates/rustycast-media/src/rhythm.rs`
- Modify: `crates/rustycast-media/Cargo.toml`, `src/lib.rs`, `src/resample.rs`, `src/decode.rs:230`, `src/analyze.rs`
- Test: `crates/rustycast-media/tests/analyze.rs`

**Interfaces:**
- Consumes: `MusicalKey::new`.
- Produces: `Rhythm { bpm: Option<f64>, bpm_confidence: f32, key: Option<MusicalKey>, key_confidence: f32, beats: Vec<f32>, stability: f32 }` (`Clone, Debug, Default, PartialEq`), `RHYTHM_VERSION: i64`, `DOUBTFUL_BPM: f32`, `DOUBTFUL_KEY: f32`, `detect_rhythm(&Path, impl Fn() -> bool) -> Result<Rhythm, AnalysisError>`, y dentro del crate `RhythmBuilder::{new, add, finish}` y `read_all`.

- [ ] **Paso 1: pruebas que fallan**, al final de `tests/analyze.rs`.

```rust
/// A drum on every beat, after `lead` seconds of silence.
fn drums(bpm: f32, lead: f32, secs: f32) -> Vec<f32> {
    let period = 60.0 / bpm;
    let beat = |i: usize| {
        let t = (i as f32 / RATE as f32) % period;
        0.8 * (-30.0 * t).exp() * (2.0 * PI * 60.0 * t).sin()
            + 0.3 * (-200.0 * t).exp() * (2.0 * PI * 3000.0 * t).sin()
    };
    [silence(lead), (0..(secs * RATE as f32) as usize).map(beat).collect()].concat()
}

/// Chords of two seconds with some overtones. Notes are semitones from the A at 220 Hz.
fn chords(progression: &[[i32; 3]], secs: f32) -> Vec<f32> {
    (0..(secs * RATE as f32) as usize)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let chord = progression[(t / 2.0) as usize % progression.len()];
            let tone = |note: i32| {
                let hz = 220.0 * 2f32.powf(note as f32 / 12.0);
                (1..4).map(|n| (2.0 * PI * hz * n as f32 * t).sin() / (n * n) as f32).sum::<f32>()
            };
            // The lowest note is the root and is also heard an octave below.
            0.1 * (chord.iter().map(|n| tone(*n)).sum::<f32>() + tone(chord[0] - 12))
        })
        .collect()
}

fn rhythm(path: &Path) -> Rhythm {
    detect_rhythm(path, || false).unwrap()
}

#[test]
fn the_tempo_of_a_drum_is_found() {
    let dir = tempfile::tempdir().unwrap();
    for bpm in [90.0, 120.0, 174.0] {
        let found = rhythm(&write(dir.path(), "a.wav", &drums(bpm, 0.0, 40.0))).bpm.unwrap();
        let right = [0.5, 1.0, 2.0].iter().any(|n| (found / (bpm as f64 * n) - 1.0).abs() < 0.02);
        assert!(right, "{found} instead of {bpm}");
    }
}

#[test]
fn beats_are_counted_from_the_start_of_the_file() {
    let dir = tempfile::tempdir().unwrap();
    // The drum falls 0.2 s after every half second. Cutting off the silence would move it.
    let found = rhythm(&write(dir.path(), "a.wav", &drums(120.0, 3.2, 40.0)));
    let beats: Vec<f32> = found.beats.into_iter().filter(|b| (5.0..40.0).contains(b)).collect();
    assert!(beats.len() > 20, "{}", beats.len());
    let on_time = beats.iter().filter(|b| ((*b - 0.2 + 0.25) % 0.5 - 0.25).abs() < 0.06).count();
    assert!(on_time * 10 >= beats.len() * 9, "{on_time} of {}", beats.len());
}

#[test]
fn the_key_of_simple_chords_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let minor = chords(&[[0, 3, 7], [5, 8, 12], [7, 11, 14], [0, 3, 7]], 40.0);
    let major = chords(&[[3, 7, 10], [8, 12, 15], [10, 14, 17], [3, 7, 10]], 40.0);
    for (audio, name) in [(minor, "8A"), (major, "8B")] {
        let found = rhythm(&write(dir.path(), "a.wav", &audio)).key.unwrap();
        let expected = MusicalKey::parse(name).unwrap();
        assert!(expected.compatible().contains(&found), "{found} instead of {name}");
    }
}

#[test]
fn what_has_no_tempo_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let jingle = write(dir.path(), "a.wav", &drums(120.0, 0.0, 20.0));
    assert_eq!(rhythm(&jingle), Rhythm::default());
    let set = write(dir.path(), "b.wav", &drums(120.0, 0.0, 601.0));
    assert_eq!(rhythm(&set), Rhythm::default());
    let nothing = rhythm(&write(dir.path(), "c.wav", &silence(40.0)));
    assert_eq!((nothing.bpm, nothing.beats.len()), (None, 0));
    let song = write(dir.path(), "d.wav", &drums(120.0, 0.0, 40.0));
    assert!(matches!(detect_rhythm(&song, || true), Err(AnalysisError::Cancelled)));
}
```

- [ ] **Paso 2: comprobar que fallan.** `cargo test -p rustycast-media --test analyze` no compila: `cannot find function detect_rhythm`.

- [ ] **Paso 3: dependencia.** En `Cargo.toml` del crate, bajo `[dependencies]`:

```toml
# Pinned, because another version may find other values. See RHYTHM_VERSION.
stratum-dsp = "=2.2.0"
```

- [ ] **Paso 4: frecuencia de destino libre.** En `resample.rs`, borrar el `use` de `SAMPLE_RATE_HZ` y cambiar el comentario del tipo y el constructor. En `decode.rs` la llamada pasa a ser `Resampler::new(new_rate, SAMPLE_RATE_HZ)`, con `use rustycast_dsp::SAMPLE_RATE_HZ;` si aún no está.

```rust
/// Converts the rate of interleaved stereo audio without adding delay.
```

```rust
    /// Returns `None` when no conversion is necessary.
    pub fn new(from: u32, to: u32) -> Result<Option<Self>, String> {
        if from == to {
            return Ok(None);
        }
        let inner =
            Fft::<f32>::new(from as usize, to as usize, CHUNK_FRAMES, 2, FixedSync::Input)
                .map_err(|e| e.to_string())?;
        Ok(Some(Self {
            skip: inner.output_delay(),
            output: vec![0.0; inner.output_frames_max() * 2],
            pending: Vec::with_capacity(CHUNK_FRAMES * 8),
            frames_in: 0,
            frames_out: 0,
            ratio: to as f64 / from as f64,
            inner,
        }))
    }
```

- [ ] **Paso 5: lectura compartida.** En `analyze.rs`, extraer el bucle de lectura y usarlo en `analyze`. El cuerpo que procesa cada bloque no cambia.

```rust
/// Decodes a whole file block by block and returns its number of frames. `cancelled` is polled
/// regularly.
pub(crate) fn read_all(
    path: &Path,
    cancelled: impl Fn() -> bool,
    mut each: impl FnMut(&[f32]) -> Result<(), AnalysisError>,
) -> Result<u64, AnalysisError> {
    let mut decoder = Decoder::open(path)?;
    let mut audio = Vec::new();
    loop {
        if cancelled() {
            return Err(AnalysisError::Cancelled);
        }
        audio.clear();
        let more = match decoder.read(&mut audio) {
            Ok(more) => more,
            // Damage near the end still leaves a playable track, exactly as when it goes on air.
            Err(e) if decoder.frames() > SAMPLE_RATE_HZ as u64 * 10 => {
                tracing::debug!(file = %path.display(), "analysis stopped early: {e}");
                false
            }
            Err(e) => return Err(e.into()),
        };
        each(&audio)?;
        if !more {
            return Ok(decoder.frames());
        }
    }
}
```

El principio de `analyze` queda así, y `duration` usa el valor devuelto:

```rust
    let mut meter = EbuR128::new(2, SAMPLE_RATE_HZ, Mode::I | Mode::TRUE_PEAK)?;
    let mut weighting = KWeighting::new();
    let mut fingerprint = FingerprintBuilder::new();
    let mut hops: Vec<(f32, f32)> = Vec::new();
    let (mut energy, mut peak, mut frames) = (0.0f64, 0.0f32, 0usize);
    let length = read_all(path, cancelled, |audio| {
        meter.add_frames_f32(audio)?;
        fingerprint.add(audio);
        for frame in audio.chunks_exact(2) {
            energy += weighting.energy([frame[0], frame[1]]);
            peak = peak.max(frame[0].abs()).max(frame[1].abs());
            frames += 1;
            if frames == HOP_FRAMES {
                hops.push((energy_to_lufs(energy / HOP_FRAMES as f64), peak));
                (energy, peak, frames) = (0.0, 0.0, 0);
            }
        }
        Ok(())
    })?;
    if frames > 0 {
        hops.push((energy_to_lufs(energy / frames as f64), peak));
    }

    let duration = length as f64 / SAMPLE_RATE_HZ as f64;
```

- [ ] **Paso 6: `rhythm.rs`.** En `lib.rs`: `mod rhythm;` y `pub use rhythm::{DOUBTFUL_BPM, DOUBTFUL_KEY, RHYTHM_VERSION, Rhythm, detect_rhythm};`.

```rust
//! Tempo, key and beats of a song. The only place that knows which library finds them.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use rustycast_dsp::SAMPLE_RATE_HZ;
use stratum_dsp::{AnalysisConfig, Key, analyze_audio};

use crate::analyze::read_all;
use crate::resample::Resampler;
use crate::{AnalysisError, MusicalKey};

/// Increases when the results change enough to go through the library again.
pub const RHYTHM_VERSION: i64 = 1;

/// Below these confidences a value is likely to be wrong.
pub const DOUBTFUL_BPM: f32 = 0.3;
pub const DOUBTFUL_KEY: f32 = 0.4;

/// The rate that the detector is tuned for.
const RATE: u32 = 44_100;
/// Jingles have no tempo worth knowing.
const MIN_SAMPLES: usize = 30 * RATE as usize;
/// Longer recordings have more than one tempo, and would need too much memory.
const MAX_SAMPLES: usize = 600 * RATE as usize;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rhythm {
    /// Rounded to two decimals.
    pub bpm: Option<f64>,
    pub bpm_confidence: f32,
    pub key: Option<MusicalKey>,
    pub key_confidence: f32,
    /// Seconds from the start of the file.
    pub beats: Vec<f32>,
    /// From 0, when the beats are unusable, to 1.
    pub stability: f32,
}

/// Collects a song as mono audio, because the detector wants all of it at once.
pub(crate) struct RhythmBuilder {
    resampler: Option<Resampler>,
    stereo: Vec<f32>,
    mono: Vec<f32>,
    given_up: bool,
}

impl RhythmBuilder {
    pub fn new() -> Self {
        Self {
            resampler: Resampler::new(SAMPLE_RATE_HZ, RATE).expect("both rates are supported"),
            stereo: Vec::new(),
            mono: Vec::new(),
            given_up: false,
        }
    }

    pub fn add(&mut self, audio: &[f32]) {
        self.convert(|resampler, out| resampler.push(audio, out));
    }

    fn convert(
        &mut self,
        run: impl FnOnce(&mut Resampler, &mut Vec<f32>) -> Result<(), String>,
    ) {
        let Some(resampler) = self.resampler.as_mut().filter(|_| !self.given_up) else { return };
        self.stereo.clear();
        if let Err(e) = run(resampler, &mut self.stereo) {
            tracing::warn!("tempo and key: {e}");
            self.given_up = true;
        }
        let mono = self.stereo.chunks_exact(2).map(|f| ((f[0] + f[1]) / 2.0).clamp(-1.0, 1.0));
        self.mono.extend(mono);
        self.given_up |= self.mono.len() > MAX_SAMPLES;
        if self.given_up {
            self.mono = Vec::new();
        }
    }

    /// Without a result there are simply no values. That never makes a file unplayable.
    pub fn finish(mut self) -> Rhythm {
        self.convert(|resampler, out| resampler.finish(out));
        if self.mono.len() < MIN_SAMPLES {
            return Rhythm::default();
        }
        let run = || analyze_audio(&self.mono, RATE, &AnalysisConfig::default());
        let found = match catch_unwind(AssertUnwindSafe(run)) {
            Ok(Ok(found)) => found,
            Ok(Err(e)) => {
                tracing::warn!("tempo and key: {e}");
                return Rhythm::default();
            }
            Err(_) => {
                tracing::warn!("tempo and key: the detector crashed");
                return Rhythm::default();
            }
        };
        let bpm = (20.0..=300.0)
            .contains(&found.bpm)
            .then(|| (found.bpm as f64 * 100.0).round() / 100.0);
        Rhythm {
            bpm,
            bpm_confidence: found.bpm_confidence,
            key: found.key.map(|key| match key {
                Key::Major(pitch) => MusicalKey::new(pitch as u8, true),
                Key::Minor(pitch) => MusicalKey::new(pitch as u8, false),
            }),
            key_confidence: found.key_confidence,
            beats: if bpm.is_some() { found.beat_grid.beats } else { Vec::new() },
            stability: found.grid_stability,
        }
    }
}

/// Only tempo, key and beats, for songs whose other analysis is done already.
pub fn detect_rhythm(
    path: &Path,
    cancelled: impl Fn() -> bool,
) -> Result<Rhythm, AnalysisError> {
    let mut rhythm = RhythmBuilder::new();
    read_all(path, cancelled, |audio| {
        rhythm.add(audio);
        Ok(())
    })?;
    Ok(rhythm.finish())
}
```

- [ ] **Paso 7: comprobar.** `cargo test -p rustycast-media`: pasan las nuevas y todas las anteriores. Si `beats_are_counted_from_the_start_of_the_file` falla por un desplazamiento constante de 3,2 s, el detector recorta el silencio: no se cambia la prueba, se suma el recorte en `finish`.
- [ ] **Paso 8: licencias y estilo.** `cargo deny check licenses` y `cargo clippy -p rustycast-media --all-targets -- -D warnings`, sin errores.
- [ ] **Paso 9: commit.**

```bash
git add Cargo.lock crates/rustycast-media
git commit -m "feat(media): find tempo, key and beats"
```

---

### Tarea 3: medición con música real

**Punto de control: necesita al usuario.** Las tareas 4 a 9 no empiezan hasta que se cumplan los mínimos o el usuario decida seguir.

**Files:**
- Create: `crates/rustycast-media/examples/rhythm.rs`
- Modify: `crates/rustycast-media/src/rhythm.rs` (umbrales)

**Interfaces:**
- Consumes: `detect_rhythm`, `MusicalKey::{parse, compatible}`.

- [ ] **Paso 1: herramienta.**

```rust
//! Compares the detector with known values:
//!
//! `cargo run --release -p rustycast-media --example rhythm -- FOLDER LIST.csv`
//!
//! Every line of the list is `file,bpm,key`. Without a list, one is printed for all files in the
//! folder, with the detected values, to be corrected by hand.

use std::path::Path;
use std::time::Instant;

use rustycast_media::{MusicalKey, Rhythm, Support, detect_rhythm, support};

struct Known {
    file: String,
    bpm: f64,
    key: MusicalKey,
}

fn parse(line: &str) -> Option<Known> {
    // From the right, because names of files may contain commas.
    let mut parts = line.rsplitn(3, ',');
    let key = MusicalKey::parse(parts.next()?)?;
    let bpm = parts.next()?.trim().parse().ok()?;
    Some(Known { file: parts.next()?.trim_matches('"').to_owned(), bpm, key })
}

fn near(found: Option<f64>, bpm: f64) -> bool {
    found.is_some_and(|f| (f / bpm - 1.0).abs() <= 0.04)
}

fn octave(found: Option<f64>, bpm: f64) -> bool {
    [0.5, 1.0, 2.0].iter().any(|n| near(found, bpm * n))
}

fn fits(found: Option<MusicalKey>, key: MusicalKey) -> bool {
    found.is_some_and(|f| key.compatible().contains(&f))
}

fn share(results: &[(Known, Rhythm)], right: impl Fn(&Known, &Rhythm) -> bool) -> f64 {
    let n = results.iter().filter(|(k, r)| right(k, r)).count();
    100.0 * n as f64 / results.len().max(1) as f64
}

/// How many values each threshold keeps, and how many of those are right.
fn thresholds(name: &str, values: &[(f32, bool)]) {
    println!("\n{name}: threshold, kept, right");
    for step in 0..10 {
        let limit = step as f32 / 10.0;
        let kept: Vec<bool> = values.iter().filter(|v| v.0 >= limit).map(|v| v.1).collect();
        let right = kept.iter().filter(|r| **r).count();
        println!(
            "{limit:.1}  {:5.1} %  {:5.1} %",
            100.0 * kept.len() as f64 / values.len().max(1) as f64,
            100.0 * right as f64 / kept.len().max(1) as f64
        );
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let folder = args.next().ok_or("usage: rhythm FOLDER [LIST.csv]")?;
    let folder = Path::new(&folder);
    let Some(list) = args.next() else {
        for entry in std::fs::read_dir(folder)? {
            let path = entry?.path();
            if support(&path) == Support::NotAudio {
                continue;
            }
            let r = detect_rhythm(&path, || false)?;
            let key = r.key.map_or("?".to_owned(), |k| k.to_string());
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            println!("{name},{},{key}", r.bpm.unwrap_or(0.0));
        }
        return Ok(());
    };

    let mut results = Vec::new();
    let started = Instant::now();
    for line in std::fs::read_to_string(list)?.lines().filter(|l| !l.trim().is_empty()) {
        let Some(known) = parse(line) else {
            eprintln!("ignored: {line}");
            continue;
        };
        let r = detect_rhythm(&folder.join(&known.file), || false)?;
        println!(
            "{} {} {}: {} instead of {} ({:.2}), {} instead of {} ({:.2})",
            if octave(r.bpm, known.bpm) { "ok " } else { "BAD" },
            if fits(r.key, known.key) { "ok " } else { "BAD" },
            known.file,
            r.bpm.unwrap_or(0.0),
            known.bpm,
            r.bpm_confidence,
            r.key.map_or("nothing".to_owned(), |k| k.to_string()),
            known.key,
            r.key_confidence,
        );
        results.push((known, r));
    }
    let seconds = started.elapsed().as_secs_f64() / results.len().max(1) as f64;
    println!("\n{} songs, {seconds:.2} s each", results.len());
    println!("tempo             {:5.1} %", share(&results, |k, r| near(r.bpm, k.bpm)));
    println!("tempo, or x2, /2  {:5.1} % (at least 85)", share(&results, |k, r| octave(r.bpm, k.bpm)));
    println!("key               {:5.1} %", share(&results, |k, r| r.key == Some(k.key)));
    println!("key or compatible {:5.1} % (at least 70)", share(&results, |k, r| fits(r.key, k.key)));
    let tempo: Vec<_> =
        results.iter().map(|(k, r)| (r.bpm_confidence, octave(r.bpm, k.bpm))).collect();
    let key: Vec<_> = results.iter().map(|(k, r)| (r.key_confidence, fits(r.key, k.key))).collect();
    thresholds("tempo", &tempo);
    thresholds("key", &key);
    Ok(())
}
```

- [ ] **Paso 2: pedir la referencia al usuario.** Una carpeta con unas 50 canciones y sus valores de Mixed In Key, Traktor o Rekordbox. Si no los tiene, generar la lista sin segundo argumento, fuera del repositorio, y que el usuario corrija los valores.
- [ ] **Paso 3: medir.** Con `CARPETA` y `LISTA` del usuario. En macOS, `maximum resident set size` da la memoria.

```bash
cargo build --release -p rustycast-media --example rhythm
/usr/bin/time -l target/release/examples/rhythm CARPETA LISTA
```

- [ ] **Paso 4: decidir.** Si el tempo queda por debajo de 85 % o la tonalidad por debajo de 70 %, parar y mostrar los resultados al usuario. Las opciones son aceptar, escribir un detector propio o dejar esa parte fuera.
- [ ] **Paso 5: umbrales.** Para cada valor, tomar el umbral más bajo cuya columna `right` llegue a 90 %. Si ninguno llega, el de mayor acierto que conserve al menos la mitad. Escribirlos en `DOUBTFUL_BPM` y `DOUBTFUL_KEY`.
- [ ] **Paso 6: anotar** aciertos, tiempo, memoria y equipo al final de este plan, en **Medición**, sin nombres de canciones.
- [ ] **Paso 7: commit.**

```bash
git add crates/rustycast-media docs/superpowers/plans/2026-12-27-tempo-and-key-phase-1-detection.md
git commit -m "feat(media): measure the detector against known songs"
```

---

### Tarea 4: análisis y etiquetas

**Files:**
- Modify: `crates/rustycast-media/src/analyze.rs`, `src/tags.rs`
- Test: `crates/rustycast-media/tests/analyze.rs`, `tests/decode.rs`

**Interfaces:**
- Consumes: `RhythmBuilder`, `MusicalKey::parse`.
- Produces: `Analysis.rhythm: Rhythm`, `Tags.bpm: Option<f64>`, `Tags.key: Option<MusicalKey>`.

- [ ] **Paso 1: pruebas que fallan.** En `tests/analyze.rs`:

```rust
#[test]
fn one_pass_finds_the_tempo_as_well() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(dir.path(), "a.wav", &drums(120.0, 0.0, 40.0));
    let a = run(&path);
    assert!(a.rhythm.bpm.is_some());
    assert_eq!(a.rhythm, rhythm(&path));
    assert_eq!(run(&write(dir.path(), "b.wav", &silence(40.0))).rhythm, Rhythm::default());
}
```

En `tests/decode.rs`:

```rust
#[test]
fn tempo_and_key_are_read_from_tags() {
    use lofty::config::WriteOptions;
    use lofty::tag::{ItemKey, Tag, TagExt, TagType};

    if !ffmpeg_available() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let cases = [
        ("a.mp3", TagType::Id3v2, ItemKey::IntegerBpm, "124", "Am", Some(124.0), Some("8A")),
        ("a.flac", TagType::VorbisComments, ItemKey::Bpm, "123.97", "12B", Some(123.97), Some("12B")),
        ("a.m4a", TagType::Mp4Ilst, ItemKey::Bpm, "99,5", "1m", Some(99.5), Some("8A")),
        ("b.mp3", TagType::Id3v2, ItemKey::IntegerBpm, "0", "unknown", None, None),
    ];
    for (name, kind, item, bpm, key, expected_bpm, expected_key) in cases {
        let path = dir.path().join(name);
        let made = std::process::Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "sine=duration=1"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(made.success());
        let mut tag = Tag::new(kind);
        tag.insert_text(item, bpm.into());
        tag.insert_text(ItemKey::InitialKey, key.into());
        tag.save_to_path(&path, WriteOptions::default()).unwrap();
        let tags = Tags::read(&path).unwrap();
        assert_eq!(tags.bpm, expected_bpm, "{name}");
        assert_eq!(tags.key.map(|k| k.to_string()).as_deref(), expected_key, "{name}");

        // Editing other tags keeps them.
        let edit = TagEdit { title: Some("New".into()), ..Default::default() };
        Tags::write(&path, &edit).unwrap();
        assert_eq!(Tags::read(&path).unwrap().bpm, expected_bpm, "{name}");
    }
}
```

- [ ] **Paso 2: comprobar que fallan.** `cargo test -p rustycast-media` no compila: `no field rhythm` y `no field bpm`.

- [ ] **Paso 3: análisis.** En `analyze.rs`, `use crate::rhythm::{Rhythm, RhythmBuilder};`, el campo `pub rhythm: Rhythm` en `Analysis`, `let mut rhythm = RhythmBuilder::new();` junto a los otros, `rhythm.add(audio);` tras `fingerprint.add(audio);` y, en el resultado:

```rust
        // Practically silent files are not worth the time.
        rhythm: if lufs.is_some() { rhythm.finish() } else { Rhythm::default() },
```

El comentario del módulo pasa a decir `loudness, cue points, tempo and key, the waveform for display and a fingerprint for finding duplicates`.

- [ ] **Paso 4: etiquetas.** En `tags.rs`, dos campos de `Tags` después de `year`:

```rust
    pub bpm: Option<f64>,
    pub key: Option<MusicalKey>,
```

En `Tags::read`, después de `tags.year`:

```rust
            tags.bpm = tags.bpm.or_else(|| {
                // MP3 only knows whole numbers.
                let text = text(ItemKey::Bpm).or_else(|| text(ItemKey::IntegerBpm))?;
                let bpm: f64 = text.replace(',', ".").parse().ok()?;
                (20.0..=300.0).contains(&bpm).then(|| (bpm * 100.0).round() / 100.0)
            });
            tags.key = tags.key.or_else(|| MusicalKey::parse(&text(ItemKey::InitialKey)?));
```

- [ ] **Paso 5: comprobar.** `cargo test -p rustycast-media`: todo pasa.
- [ ] **Paso 6: commit.**

```bash
git add crates/rustycast-media
git commit -m "feat(media): tempo and key in the analysis and from tags"
```

---

### Tarea 5: base de datos

**Files:**
- Create: `crates/rustycast-store/src/v6.sql`
- Modify: `crates/rustycast-store/Cargo.toml`, `src/db.rs`, `src/library.rs`
- Test: `crates/rustycast-store/tests/store.rs`

**Interfaces:**
- Consumes: `Rhythm`, `MusicalKey`, `RHYTHM_VERSION`, `DOUBTFUL_BPM`, `DOUBTFUL_KEY`.
- Produces: `FileInfo.{bpm: Option<f64>, key: Option<MusicalKey>}`, `AnalysisResult.rhythm: Rhythm`, `Track.{tempo: Tempo, key: TrackKey}`, `ValueSource`, `TrackSort::{Tempo, Key}`, `TrackQuery.{bpm_min, bpm_max: Option<f64>, key: Option<String>, compatible: bool}`, `LibraryStats.rhythm_pending: i64`, `Store::next_without_rhythm(&[i64]) -> Result<Option<(i64, String)>>`, `Store::save_rhythm(i64, Option<f64>, Option<MusicalKey>, &Rhythm) -> Result<()>`, `Store::set_rhythm(i64, Option<f64>, Option<MusicalKey>) -> Result<()>`.

- [ ] **Paso 1: dependencias.** En `Cargo.toml`: `rustycast-media.workspace = true` bajo `[dependencies]`.

- [ ] **Paso 2: pruebas que fallan.** En `tests/store.rs`, `use rustycast_media::{MusicalKey, RHYTHM_VERSION, Rhythm};`, `rhythm: Rhythm::default(),` en el resultado de `analysis`, y:

```rust
fn key(text: &str) -> Option<MusicalKey> {
    Some(MusicalKey::parse(text).unwrap())
}

fn rhythm(bpm: f64, code: &str) -> Rhythm {
    Rhythm {
        bpm: Some(bpm),
        bpm_confidence: 1.0,
        key: key(code),
        key_confidence: 0.1,
        beats: vec![0.5, 1.0],
        stability: 0.9,
    }
}

#[test]
fn corrections_win_over_tags_and_tags_over_the_analysis() {
    let (_dir, s) = store();
    let mut f = file("a.mp3", "A", "a");
    let id = s.save_file(&f).unwrap();
    let values = || {
        let t = s.track(id).unwrap();
        (t.tempo.value, t.tempo.source, t.key.value, t.key.source)
    };
    assert_eq!(values(), (None, None, None, None));
    let result = AnalysisResult { rhythm: rhythm(123.97, "8A"), ..analysis(1) };
    s.save_analysis(id, &result).unwrap();
    let found = Some(ValueSource::Analysis);
    assert_eq!(values(), (Some(123.97), found, key("8A"), found));
    let t = s.track(id).unwrap();
    assert_eq!((t.tempo.doubtful, t.key.doubtful), (false, true));

    // Tags that change without the audio
    (f.bpm, f.key) = (Some(124.0), key("9A"));
    s.save_tags(id, &f, &[1]).unwrap();
    let tag = Some(ValueSource::Tag);
    assert_eq!(values(), (Some(124.0), tag, key("9A"), tag));
    assert!(!s.track(id).unwrap().key.doubtful, "only what was detected can be doubtful");

    // Each value on its own
    s.set_rhythm(id, Some(62.0), None).unwrap();
    let manual = Some(ValueSource::Manual);
    assert_eq!(values(), (Some(62.0), manual, key("9A"), tag));

    // A new analysis, a changed file and a move keep the correction.
    s.save_analysis(id, &result).unwrap();
    f.bpm = None;
    s.save_file(&f).unwrap();
    s.move_track(id, "b.mp3").unwrap();
    assert_eq!(values().0, Some(62.0));
    s.set_rhythm(id, None, None).unwrap();
    assert_eq!(values(), (Some(123.97), found, key("9A"), tag));
}

#[test]
fn songs_from_before_get_their_tempo_later() {
    let (_dir, s) = store();
    let old = s.save_file(&file("old.mp3", "A", "old")).unwrap();
    s.save_analysis(old, &analysis(1)).unwrap();
    assert_eq!(s.next_without_rhythm(&[]).unwrap(), None);
    s.save_file(&file("old.mp3", "A", "old")).unwrap();
    assert_eq!(s.next_without_rhythm(&[]).unwrap(), None, "the whole analysis comes first");
    s.save_analysis(old, &analysis(1)).unwrap();

    // As version 5 left it.
    let path = s.path().to_owned();
    drop(s);
    let c = rusqlite::Connection::open(&path).unwrap();
    c.execute("UPDATE track SET rhythm = 0", []).unwrap();
    drop(c);
    let s = Store::open(&path).unwrap();
    assert_eq!(s.library_stats().unwrap().rhythm_pending, 1);
    assert_eq!(s.next_without_rhythm(&[]).unwrap(), Some((old, "old.mp3".into())));
    assert_eq!(s.next_without_rhythm(&[old]).unwrap(), None);
    // Without a result it is not tried again.
    s.save_rhythm(old, Some(100.0), None, &Rhythm::default()).unwrap();
    assert_eq!(s.next_without_rhythm(&[]).unwrap(), None);
    assert_eq!(s.library_stats().unwrap().rhythm_pending, 0);
    let t = s.track(old).unwrap();
    assert_eq!((t.tempo.value, t.analysis), (Some(100.0), AnalysisState::Done));
    assert!(matches!(
        s.save_rhythm(999, None, None, &Rhythm::default()),
        Err(StoreError::NotFound)
    ));
}

#[test]
fn a_database_of_version_5_keeps_its_songs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    let c = rusqlite::Connection::open(&path).unwrap();
    for sql in [
        include_str!("../src/schema.sql"),
        include_str!("../src/v2.sql"),
        include_str!("../src/v3.sql"),
        include_str!("../src/v4.sql"),
        include_str!("../src/v5.sql"),
    ] {
        c.execute_batch(sql).unwrap();
    }
    c.execute_batch(
        "INSERT INTO track (path, folder, size, mtime, title, added_at, analysis, cue_in)
         VALUES ('a.mp3', '', 1, 1, 'a', 1, 'done', 3.0);
         PRAGMA user_version = 5;",
    )
    .unwrap();
    drop(c);
    let s = Store::open(&path).unwrap();
    let (id, _) = s.next_without_rhythm(&[]).unwrap().unwrap();
    let t = s.track(id).unwrap();
    assert_eq!((t.manual.cue_in, t.tempo.value, t.key.value), (Some(3.0), None, None));
    assert_eq!(RHYTHM_VERSION, 1);
}

#[test]
fn songs_are_found_by_tempo_and_key() {
    let (_dir, s) = store();
    for (name, bpm, code) in
        [("a", 119.0, "8A"), ("b", 120.0, "9A"), ("c", 126.0, "8B"), ("d", 123.0, "2A")]
    {
        let id = s.save_file(&file(name, "A", name)).unwrap();
        let result = AnalysisResult { rhythm: rhythm(bpm, code), ..analysis(1) };
        s.save_analysis(id, &result).unwrap();
    }
    s.save_file(&file("e", "A", "e")).unwrap();
    let titles = |q: TrackQuery| {
        s.tracks(&q).unwrap().0.into_iter().map(|t| t.title).collect::<String>()
    };
    let all = TrackQuery::default;
    assert_eq!(titles(TrackQuery { bpm_min: Some(120.0), bpm_max: Some(126.0), ..all() }), "bcd");
    let eight = || TrackQuery { key: Some("8A".into()), ..all() };
    assert_eq!(titles(eight()), "a");
    assert_eq!(titles(TrackQuery { compatible: true, ..eight() }), "abc");
    assert_eq!(titles(TrackQuery { key: Some("nonsense".into()), ..all() }), "");
    let sorted = |sort, descending| titles(TrackQuery { sort, descending, ..all() });
    assert_eq!(sorted(TrackSort::Tempo, false), "abdce", "without a value comes last");
    assert_eq!(sorted(TrackSort::Tempo, true), "cdbae");
    assert_eq!(sorted(TrackSort::Key, false), "dacbe");
}
```

- [ ] **Paso 3: comprobar que fallan.** `cargo test -p rustycast-store` no compila: `no field rhythm`.

- [ ] **Paso 4: migración.** `v6.sql`, y su `include_str!("v6.sql"),` al final de `MIGRATIONS` en `db.rs`.

```sql
-- Tempo and key. What somebody corrected wins over the tags of the file, and those win over what
-- was detected. Keys are numbers from 0 (1A) and 1 (1B) to 23 (12B).
ALTER TABLE track ADD COLUMN bpm REAL;
ALTER TABLE track ADD COLUMN music_key INTEGER;
ALTER TABLE track ADD COLUMN tag_bpm REAL;
ALTER TABLE track ADD COLUMN tag_key INTEGER;
ALTER TABLE track ADD COLUMN auto_bpm REAL;
ALTER TABLE track ADD COLUMN auto_key INTEGER;
ALTER TABLE track ADD COLUMN bpm_confidence REAL NOT NULL DEFAULT 0;
ALTER TABLE track ADD COLUMN key_confidence REAL NOT NULL DEFAULT 0;
-- Version of the detector that has been through it, or 0.
ALTER TABLE track ADD COLUMN rhythm INTEGER NOT NULL DEFAULT 0;

-- Apart, so that lists do not read it.
CREATE TABLE track_rhythm (
    track INTEGER PRIMARY KEY REFERENCES track(id) ON DELETE CASCADE,
    -- Seconds, as 32-bit floating point numbers in little-endian order.
    beats BLOB NOT NULL,
    stability REAL NOT NULL
);
```

- [ ] **Paso 5: tipos en `library.rs`.**

```rust
use rustycast_media::{DOUBTFUL_BPM, DOUBTFUL_KEY, MusicalKey, RHYTHM_VERSION, Rhythm};

/// The values that count.
const BPM: &str = "coalesce(t.bpm, t.tag_bpm, t.auto_bpm)";
const KEY: &str = "coalesce(t.music_key, t.tag_key, t.auto_key)";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ValueSource {
    /// Corrected by hand.
    Manual,
    /// From the tags of the file.
    Tag,
    Analysis,
}

/// Beats per minute.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, ToSchema)]
pub struct Tempo {
    /// The one that counts: `manual`, else `tag`, else `auto`.
    pub value: Option<f64>,
    pub source: Option<ValueSource>,
    pub manual: Option<f64>,
    pub tag: Option<f64>,
    pub auto: Option<f64>,
    /// `value` was detected without much confidence.
    pub doubtful: bool,
}

/// Musical key in Camelot notation, for example `8A` for A minor.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, ToSchema)]
pub struct TrackKey {
    /// The one that counts: `manual`, else `tag`, else `auto`.
    #[schema(value_type = Option<String>)]
    pub value: Option<MusicalKey>,
    pub source: Option<ValueSource>,
    #[schema(value_type = Option<String>)]
    pub manual: Option<MusicalKey>,
    #[schema(value_type = Option<String>)]
    pub tag: Option<MusicalKey>,
    #[schema(value_type = Option<String>)]
    pub auto: Option<MusicalKey>,
    /// `value` was detected without much confidence.
    pub doubtful: bool,
}

fn resolve<T>(
    manual: Option<T>,
    tag: Option<T>,
    auto: Option<T>,
) -> (Option<T>, Option<ValueSource>) {
    let from = |value: Option<T>, source| value.map(|v| (v, source));
    from(manual, ValueSource::Manual)
        .or_else(|| from(tag, ValueSource::Tag))
        .or_else(|| from(auto, ValueSource::Analysis))
        .unzip()
}

fn tempo(r: &Row) -> rusqlite::Result<Tempo> {
    let (manual, tag, auto) = (r.get("bpm")?, r.get("tag_bpm")?, r.get("auto_bpm")?);
    let (value, source) = resolve(manual, tag, auto);
    let doubtful = source == Some(ValueSource::Analysis)
        && r.get::<_, f32>("bpm_confidence")? < DOUBTFUL_BPM;
    Ok(Tempo { value, source, manual, tag, auto, doubtful })
}

fn musical_key(r: &Row) -> rusqlite::Result<TrackKey> {
    let read = |column: &str| -> rusqlite::Result<Option<MusicalKey>> {
        Ok(r.get::<_, Option<i64>>(column)?.and_then(MusicalKey::from_index))
    };
    let (manual, tag, auto) = (read("music_key")?, read("tag_key")?, read("auto_key")?);
    let (value, source) = resolve(manual, tag, auto);
    let doubtful = source == Some(ValueSource::Analysis)
        && r.get::<_, f32>("key_confidence")? < DOUBTFUL_KEY;
    Ok(TrackKey { value, source, manual, tag, auto, doubtful })
}
```

Campos nuevos: en `Track`, `pub tempo: Tempo, pub key: TrackKey,`, que `fn track` llena con `tempo: tempo(r)?, key: musical_key(r)?,`. En `FileInfo`, `pub bpm: Option<f64>, pub key: Option<MusicalKey>,`. En `AnalysisResult`, `pub rhythm: Rhythm,`. En `TrackSort`, `Tempo, Key,`. En `LibraryStats`:

```rust
    /// Analyzed, but still without tempo and key.
    pub rhythm_pending: i64,
```

En `TrackQuery`, antes de `filter`:

```rust
    /// Lowest tempo. Tracks without one are left out.
    pub bpm_min: Option<f64>,
    /// Highest tempo.
    pub bpm_max: Option<f64>,
    /// Only tracks in this key, for example `8A`.
    pub key: Option<String>,
    /// With `key`: also the keys that mix well with it.
    pub compatible: bool,
```

- [ ] **Paso 6: escritura.** `save_file` y `save_tags` completos en su SQL y parámetros:

```rust
                "INSERT INTO track (path, folder, size, mtime, title, artist, album, genre, year,
                                    has_artwork, added_at, tag_bpm, tag_key)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT (path) DO UPDATE SET
                    size = ?3, mtime = ?4, title = ?5, artist = ?6, album = ?7, genre = ?8, year = ?9,
                    has_artwork = ?10, tag_bpm = ?12, tag_key = ?13, missing_since = NULL,
                    analysis = 'pending', error = NULL, content_hash = NULL
                 RETURNING id",
```

con `f.bpm, f.key.map(MusicalKey::index)` después de `now()`. Y en `save_tags`:

```rust
                "UPDATE track SET size = ?2, mtime = ?3, title = ?4, artist = ?5, album = ?6, genre = ?7,
                 year = ?8, has_artwork = ?9, content_hash = ?10, tag_bpm = ?11, tag_key = ?12
                 WHERE id = ?1",
```

con `f.bpm, f.key.map(MusicalKey::index)` después de `content_hash`.

En `save_analysis`, `write_rhythm(t, id, &a.rhythm)?;` antes de borrar los duplicados. Funciones nuevas:

```rust
fn write_rhythm(t: &rusqlite::Transaction, id: i64, r: &Rhythm) -> Result<()> {
    found(t.execute(
        "UPDATE track SET auto_bpm = ?2, bpm_confidence = ?3, auto_key = ?4, key_confidence = ?5,
         rhythm = ?6 WHERE id = ?1",
        params![
            id,
            r.bpm,
            r.bpm_confidence,
            r.key.map(MusicalKey::index),
            r.key_confidence,
            RHYTHM_VERSION
        ],
    )?)?;
    let beats: Vec<u8> = r.beats.iter().flat_map(|b| b.to_le_bytes()).collect();
    t.execute(
        "INSERT OR REPLACE INTO track_rhythm VALUES (?1, ?2, ?3)",
        params![id, beats, r.stability],
    )?;
    Ok(())
}
```

```rust
    /// The next track without analysis, the newest first, so that uploads are ready soon.
    pub fn next_unanalyzed(&self, except: &[i64]) -> Result<Option<(i64, String)>> {
        self.next_where("analysis = 'pending'", except)
    }

    /// The next track that was analyzed before there was a tempo, or by an older detector.
    pub fn next_without_rhythm(&self, except: &[i64]) -> Result<Option<(i64, String)>> {
        self.next_where(&format!("analysis = 'done' AND rhythm < {RHYTHM_VERSION}"), except)
    }

    fn next_where(&self, condition: &str, except: &[i64]) -> Result<Option<(i64, String)>> {
        self.read(|c| {
            let mut s = c.prepare_cached(&format!(
                "SELECT id, path FROM track
                 WHERE {condition} AND missing_since IS NULL AND trashed_at IS NULL
                 ORDER BY id DESC LIMIT ?1"
            ))?;
            let mut rows = s.query([except.len() as i64 + 1])?;
            while let Some(r) = rows.next()? {
                let id = r.get(0)?;
                if !except.contains(&id) {
                    return Ok(Some((id, r.get(1)?)));
                }
            }
            Ok(None)
        })
    }

    /// Adds what an older analysis did not look for. Nothing else changes.
    pub fn save_rhythm(
        &self,
        id: i64,
        tag_bpm: Option<f64>,
        tag_key: Option<MusicalKey>,
        rhythm: &Rhythm,
    ) -> Result<()> {
        self.write(|t| {
            t.execute(
                "UPDATE track SET tag_bpm = ?2, tag_key = ?3 WHERE id = ?1",
                params![id, tag_bpm, tag_key.map(MusicalKey::index)],
            )?;
            write_rhythm(t, id, rhythm)
        })
    }

    /// Corrects tempo and key by hand. `None` returns to the value of the file or the analysis.
    pub fn set_rhythm(&self, id: i64, bpm: Option<f64>, key: Option<MusicalKey>) -> Result<()> {
        self.write(|t| {
            found(t.execute(
                "UPDATE track SET bpm = ?2, music_key = ?3 WHERE id = ?1",
                params![id, bpm, key.map(MusicalKey::index)],
            )?)
        })
    }
```

- [ ] **Paso 7: consultas.** En `tracks`, después del filtro de carpeta:

```rust
        for (limit, sign) in [(q.bpm_min, ">="), (q.bpm_max, "<=")] {
            if let Some(limit) = limit {
                args.push(Value::Real(limit));
                conditions.push(format!("{BPM} {sign} ?{}", args.len()));
            }
        }
        if let Some(text) = &q.key {
            let keys: Vec<String> = match MusicalKey::parse(text) {
                Some(key) if q.compatible => {
                    key.compatible().iter().map(|k| k.index().to_string()).collect()
                }
                Some(key) => vec![key.index().to_string()],
                None => Vec::new(),
            };
            conditions.push(format!("{KEY} IN ({})", keys.join(", ")));
        }
```

En el orden:

```rust
            TrackSort::Tempo => format!("{BPM} IS NULL, {BPM} {direction}, t.title COLLATE NOCASE"),
            TrackSort::Key => format!("{KEY} IS NULL, {KEY} {direction}, t.title COLLATE NOCASE"),
```

En `library_stats`, la consulta pasa a `&format!(…)` con una columna más al final, leída con `rhythm_pending: r.get(7)?`:

```sql
                    count(*) FILTER (WHERE trashed_at IS NULL AND missing_since IS NULL
                                     AND analysis = 'done' AND rhythm < {RHYTHM_VERSION})
```

- [ ] **Paso 8: comprobar.** `cargo test -p rustycast-store`: todo pasa.
- [ ] **Paso 9: commit.**

```bash
git add Cargo.lock crates/rustycast-store
git commit -m "feat(store): keep, find and sort by tempo and key"
```

---

### Tarea 6: biblioteca existente

**Files:**
- Modify: `crates/rustycast-server/src/library/analyze.rs`, `src/library/scan.rs:88`, `Cargo.toml`
- Test: `crates/rustycast-server/tests/server.rs`

**Interfaces:**
- Consumes: todo lo de la tarea 5 y `detect_rhythm`.

- [ ] **Paso 1: prueba que falla.** En `Cargo.toml`, `rusqlite.workspace = true` bajo `[dev-dependencies]`. En `tests/server.rs`:

```rust
/// Forty seconds of a drum at 120 beats per minute.
fn drum(path: PathBuf) {
    tone(path.clone(), 220.0, 40.0);
    let mut wav = std::fs::read(&path).unwrap();
    for (i, frame) in wav[44..].chunks_exact_mut(4).enumerate() {
        let t = (i as f32 / 48_000.0) % 0.5;
        let x = (-30.0 * t).exp() * (t * 60.0 * std::f32::consts::TAU).sin();
        let s = ((x * 28_000.0) as i16).to_le_bytes();
        frame.copy_from_slice(&[s[0], s[1], s[0], s[1]]);
    }
    std::fs::write(&path, wav).unwrap();
    let old = std::time::SystemTime::now() - Duration::from_secs(60);
    std::fs::File::options().write(true).open(path).unwrap().set_modified(old).unwrap();
}

#[test]
fn an_existing_library_gets_tempo_and_key() {
    let dir = tempfile::tempdir().unwrap();
    drum(dir.path().join("media/Drum.wav"));
    tone(dir.path().join("media/Jingle.wav"), 440.0, 5.0);
    let s = Server::open(dir);
    let admin = s.admin();
    let ready = |s: &Server, client: &Client| {
        s.wait("tempo", || {
            let stats = s.api(client, "GET", "/library", Value::Null).ok();
            stats["tracks"] == 2 && stats["pending"] == 0 && stats["rhythm_pending"] == 0
        })
    };
    ready(&s, &admin);
    let find = |s: &Server, client: &Client| {
        s.api(client, "GET", "/tracks?search=drum", Value::Null).ok()["tracks"][0].clone()
    };
    let new = find(&s, &admin);
    let bpm = new["tempo"]["value"].as_f64().unwrap();
    assert!([60.0, 120.0, 240.0].iter().any(|b| (bpm / b - 1.0).abs() < 0.02), "{bpm}");
    assert_eq!(new["tempo"]["source"], "analysis");
    let cue = json!({ "cue_in": 1.0, "cue_out": null, "mix_at": null });
    s.api(&admin, "PUT", &format!("/tracks/{}/cue", new["id"]), cue).ok();

    // As an older version would have left it
    let dir = s.shut_down();
    let c = rusqlite::Connection::open(dir.path().join("rustycast.db")).unwrap();
    c.execute_batch("UPDATE track SET rhythm = 0, auto_bpm = NULL; DELETE FROM track_rhythm;")
        .unwrap();
    drop(c);
    // Damaged since then, without anybody noticing
    let jingle = dir.path().join("media/Jingle.wav");
    let before = std::fs::metadata(&jingle).unwrap();
    std::fs::write(&jingle, vec![7; before.len() as usize]).unwrap();
    let file = std::fs::File::options().write(true).open(&jingle).unwrap();
    file.set_modified(before.modified().unwrap()).unwrap();
    let s = Server::open(dir);
    let login = json!({ "name": "Boss", "password": PASSWORD });
    let admin = s.session(&s.api(&Client::default(), "POST", "/login", login));
    ready(&s, &admin);
    let old = find(&s, &admin);
    assert_eq!(old["tempo"], new["tempo"]);
    assert_eq!((&old["analysis"], &old["manual"]["cue_in"]), (&json!("done"), &json!(1.0)));
    let jingle = s.api(&admin, "GET", "/tracks?search=jingle", Value::Null).ok()["tracks"][0].clone();
    assert_eq!((&jingle["analysis"], &jingle["tempo"]["value"]), (&json!("done"), &Value::Null));
}
```

- [ ] **Paso 2: comprobar que falla.** `cargo test -p rustycast-server --test server existing_library`: no compila, porque faltan campos en `FileInfo` y `AnalysisResult`.

- [ ] **Paso 3: escaneo.** En `scan.rs`, dentro de `describe`, tras `year: tags.year,`:

```rust
        bpm: tags.bpm,
        key: tags.key,
```

- [ ] **Paso 4: hilos.** En `analyze.rs` del servidor, importar `Rhythm, Tags, detect_rhythm` y añadir `rhythm: a.rhythm,` a `AnalysisResult`. Elegir y repartir el trabajo así:

```rust
#[derive(Clone, Copy, PartialEq)]
enum Job {
    /// Everything about a new or changed file.
    Analyze,
    /// Only what older versions did not look for.
    Rhythm,
}

/// New files first. The rest of the library can wait.
fn next_job(app: &App, busy: &[i64]) -> Result<Option<(Job, i64, String)>, StoreError> {
    if let Some((id, path)) = app.store.next_unanalyzed(busy)? {
        return Ok(Some((Job::Analyze, id, path)));
    }
    Ok(app.store.next_without_rhythm(busy)?.map(|(id, path)| (Job::Rhythm, id, path)))
}
```

En `work`, `next` y el tratamiento del resultado:

```rust
        let next = {
            let mut busy = lock(&shared.busy);
            let next = next_job(&app, &busy).unwrap_or_else(|e| {
                tracing::error!("analysis: {e}");
                None
            });
            busy.extend(next.as_ref().map(|n| n.1));
            next
        };
        let Some((job, id, path)) = next else {
            if finished > 0 {
                finished = 0;
                app.library_changed();
            }
            app.analyze.wait(&mut seen, Duration::from_secs(60));
            continue;
        };
        let result = match job {
            Job::Analyze => analyze_one(&app, shared, id, &path),
            Job::Rhythm => find_rhythm(&app, id, &path),
        };
        lock(&shared.busy).retain(|b| *b != id);
        if let Err(e) = result {
            tracing::error!(path, "analysis: {e}");
            match job {
                // Without this, the same track would be tried forever.
                Job::Analyze => {
                    let _ = app.store.mark_failed(id, &e.to_string());
                }
                // The song is fine, only the database is not. Try again later.
                Job::Rhythm => app.analyze.wait(&mut seen, Duration::from_secs(60)),
            }
        }
```

Función nueva:

```rust
fn find_rhythm(app: &App, id: i64, path: &str) -> Result<(), StoreError> {
    let file = app.config.media_dir.join(path);
    if !file.exists() {
        // The next scan finds out what happened to it.
        app.scan.notify();
        return app.store.mark_missing(&[id]);
    }
    let run = std::panic::AssertUnwindSafe(|| detect_rhythm(&file, || app.is_stopping()));
    let rhythm = match std::panic::catch_unwind(run) {
        Ok(Ok(rhythm)) => rhythm,
        Ok(Err(AnalysisError::Cancelled)) => return Ok(()),
        // It could be played before, so this does not take it off the air.
        Ok(Err(e)) => {
            tracing::warn!(path, "tempo and key: {e}");
            Rhythm::default()
        }
        Err(_) => {
            tracing::warn!(path, "tempo and key: the decoder crashed on this file");
            Rhythm::default()
        }
    };
    let tags = Tags::read(&file).unwrap_or_default();
    match app.store.save_rhythm(id, tags.bpm, tags.key, &rhythm) {
        // Deleted in the meantime.
        Err(StoreError::NotFound) => Ok(()),
        other => other,
    }
}
```

- [ ] **Paso 5: comprobar.** `cargo test -p rustycast-server --test server`: todo pasa.
- [ ] **Paso 6: commit.**

```bash
git add Cargo.lock crates/rustycast-server
git commit -m "feat(server): find tempo and key in the background"
```

---

### Tarea 7: API

**Files:**
- Modify: `crates/rustycast-server/src/http/api/library.rs`, `web/openapi.json`, `web/src/lib/schema.d.ts`, `web/src/lib/messages.ts`, `web/src/lib/texts.ts`
- Test: `crates/rustycast-server/tests/server.rs`

**Interfaces:**
- Consumes: `Store::set_rhythm`, campos nuevos de `TrackQuery`.
- Produces: `PUT /api/v1/tracks/{track}/rhythm` con `{ "bpm": number | null, "key": string | null }`, responde `Track`.

- [ ] **Paso 1: prueba que falla.**

```rust
#[test]
fn tempo_and_key_are_corrected_and_filtered() {
    let s = Server::new();
    let admin = s.admin();
    s.wait("analysis", || {
        let stats = s.api(&admin, "GET", "/library", Value::Null).ok();
        stats["tracks"] == 6 && stats["pending"] == 0
    });
    let list = |query: &str| s.api(&admin, "GET", &format!("/tracks?{query}"), Value::Null);
    let track = list("search=artist+3").ok()["tracks"][0]["id"].as_i64().unwrap();
    let put = |body: Value| s.api(&admin, "PUT", &format!("/tracks/{track}/rhythm"), body);

    let saved = put(json!({ "bpm": 123.456, "key": "8a" })).ok();
    assert_eq!((&saved["tempo"]["value"], &saved["key"]["value"]), (&json!(123.46), &json!("8A")));
    assert_eq!((&saved["tempo"]["source"], &saved["key"]["doubtful"]), (&json!("manual"), &json!(false)));
    for wrong in [json!({ "bpm": 10 }), json!({ "bpm": 301 }), json!({ "key": "13A" })] {
        assert_eq!(put(wrong).status, 422);
    }
    assert_eq!(list("bpm_min=120&bpm_max=126&key=9A&compatible=true").ok()["total"], 1);
    assert_eq!(list("key=9A").ok()["total"], 0);
    assert_eq!(list("bpm_max=100").ok()["total"], 0);
    assert_eq!(list("sort=tempo&descending=true").ok()["tracks"][0]["id"], track);
    assert_eq!((list("key=H").status, list("bpm_min=130&bpm_max=120").status), (422, 422));

    let back = put(json!({ "bpm": null, "key": null })).ok();
    assert_eq!((&back["tempo"]["value"], &back["key"]["source"]), (&Value::Null, &Value::Null));

    let user = json!({ "name": "Eva", "password": PASSWORD, "role": "operator" });
    s.api(&admin, "POST", "/users", user).ok();
    let login = json!({ "name": "Eva", "password": PASSWORD });
    let eva = s.session(&s.api(&Client::default(), "POST", "/login", login));
    let path = format!("/tracks/{track}/rhythm");
    assert_eq!(s.api(&eva, "PUT", &path, json!({ "bpm": 100 })).status, 403);
}
```

- [ ] **Paso 2: comprobar que falla.** `cargo test -p rustycast-server --test server corrected_and_filtered`: el `PUT` responde 404 o 405.

- [ ] **Paso 3: implementación.** Importar `MusicalKey` de `rustycast_media`, añadir `.routes(routes!(set_rhythm))` tras `set_cue` y:

```rust
fn parse_key(text: &str) -> ApiResult<MusicalKey> {
    MusicalKey::parse(text)
        .ok_or_else(|| ApiError::invalid("the key must be a code from 1A to 12B"))
}

#[derive(Deserialize, ToSchema)]
struct RhythmEdit {
    /// Beats per minute. `null` returns to the value of the file or the analysis.
    #[schema(minimum = 20, maximum = 300)]
    bpm: Option<f64>,
    /// Camelot code, for example `8A`. `null` returns to the value of the file or the analysis.
    key: Option<String>,
}

/// Correct tempo and key by hand. The file stays as it is.
#[utoipa::path(put, path = "/tracks/{track}/rhythm", tag = "library", params(("track" = i64, Path)),
    responses((status = OK, body = Track)))]
async fn set_rhythm(
    State(app): State<Arc<App>>,
    auth: Auth,
    Path(id): Path<i64>,
    Json(body): Json<RhythmEdit>,
) -> ApiResult<Json<Track>> {
    change(app, auth, vec![id], "track.rhythm", id.to_string(), move |a| {
        if body.bpm.is_some_and(|bpm| !(20.0..=300.0).contains(&bpm)) {
            return Err(ApiError::invalid("the tempo must be between 20 and 300"));
        }
        let bpm = body.bpm.map(|bpm| (bpm * 100.0).round() / 100.0);
        let key = body.key.as_deref().map(parse_key).transpose()?;
        a.store.set_rhythm(id, bpm, key)?;
        Ok(Json(a.store.track(id)?))
    })
    .await
}
```

En `tracks`, antes de `app.blocking`:

```rust
    if let Some(key) = &q.key {
        parse_key(key)?;
    }
    if let (Some(min), Some(max)) = (q.bpm_min, q.bpm_max)
        && min > max
    {
        return Err(ApiError::invalid("the lowest tempo must not be above the highest"));
    }
```

- [ ] **Paso 4: textos.** En `messages.ts`:

```ts
  'the key must be a code from 1A to 12B': 'La tonalidad debe ser un código de 1A a 12B',
  'the tempo must be between 20 and 300': 'El tempo debe estar entre 20 y 300',
  'the lowest tempo must not be above the highest':
    'El tempo mínimo no puede ser mayor que el máximo',
```

En `texts.ts`, tras `action.track.cue`:

```ts
  'action.track.rhythm': ['Tempo or key corrected', 'Tempo o tonalidad corregidos'],
```

- [ ] **Paso 5: descripción de la API.** `cd web && pnpm run api`. `git diff --stat` muestra `openapi.json` y `schema.d.ts`.
- [ ] **Paso 6: comprobar.** `cargo test -p rustycast-server --test server` y `cd web && pnpm run test`: todo pasa.
- [ ] **Paso 7: commit.**

```bash
git add crates/rustycast-server web
git commit -m "feat(server): correct and filter by tempo and key"
```

---

### Tarea 8: panel

**Files:**
- Create: `web/src/lib/keys.ts`, `web/src/lib/keys.test.ts`, `web/src/pages/TrackFilters.svelte`, `web/src/pages/TrackRhythm.svelte`
- Modify: `web/src/pages/Library.svelte`, `web/src/pages/TrackDialog.svelte`, `web/src/lib/texts.ts`
- Test: `web/e2e/smoke.spec.ts`

**Interfaces:**
- Consumes: `S['Track'].tempo`, `S['Track'].key`, `PUT /tracks/{track}/rhythm`.
- Produces: `KEYS: string[]`, `keyName(code: string, language: Code): string`; `TrackFilters` con `filters = $bindable<Filters>()`, `Filters { bpm_min?: number; bpm_max?: number; key?: string; compatible?: boolean }`; `TrackRhythm` con `{ track, manager, onsaved(track) }`.

- [ ] **Paso 1: prueba que falla.** `keys.test.ts`:

```ts
import { expect, test } from 'vitest'
import { KEYS, keyName } from './keys'

test('every key has a name', () => {
  expect(KEYS).toHaveLength(24)
  expect(KEYS.slice(0, 3)).toEqual(['1A', '1B', '2A'])
  const names = (language: 'en' | 'es') =>
    ['8A', '8B', '3A', '12B'].map((code) => keyName(code, language))
  expect(names('en')).toEqual(['A minor', 'C major', 'B♭ minor', 'E major'])
  expect(names('es')).toEqual(['La menor', 'Do mayor', 'Si♭ menor', 'Mi mayor'])
  expect(new Set(KEYS.map((code) => keyName(code, 'es'))).size).toBe(24)
})
```

`cd web && pnpm run test`: falla, no existe `./keys`. El idioma llega como parámetro porque `i18n.svelte.ts` necesita un navegador.

- [ ] **Paso 2: `keys.ts`.**

```ts
import type { Code } from './i18n.svelte'

/** Notes of the minor (A) and major (B) keys, from number 1 to 12. */
const NOTES = [
  ['A♭', 'B'],
  ['E♭', 'F♯'],
  ['B♭', 'D♭'],
  ['F', 'A♭'],
  ['C', 'E♭'],
  ['G', 'B♭'],
  ['D', 'F'],
  ['A', 'C'],
  ['E', 'G'],
  ['B', 'D'],
  ['F♯', 'A'],
  ['D♭', 'E'],
]
const SPANISH: Record<string, string> = {
  A: 'La',
  B: 'Si',
  C: 'Do',
  D: 'Re',
  E: 'Mi',
  F: 'Fa',
  G: 'Sol',
}

/** All codes, in the order of the wheel. */
export const KEYS = NOTES.flatMap((_, i) => [`${i + 1}A`, `${i + 1}B`])

/** `8A` is A minor. */
export function keyName(code: string, language: Code): string {
  const major = code.endsWith('B')
  const note = NOTES[parseInt(code) - 1]?.[major ? 1 : 0]
  if (!note) return code
  return language === 'es'
    ? `${SPANISH[note[0]!]}${note.slice(1)} ${major ? 'mayor' : 'menor'}`
    : `${note} ${major ? 'major' : 'minor'}`
}
```

`pnpm run test`: pasa. Tras el paso 3, `every text is used` falla hasta terminar el paso 6.

- [ ] **Paso 3: textos.** En `texts.ts`, junto a `track.*` y `library.*`:

```ts
  'track.bpm': ['BPM', 'BPM'],
  'track.key': ['Key', 'Tonalidad'],
  'track.doubtful': ['uncertain', 'dudoso'],
  'rhythm.title': ['Tempo and key', 'Tempo y tonalidad'],
  'rhythm.half': ['Half the tempo', 'Mitad del tempo'],
  'rhythm.double': ['Twice the tempo', 'Doble del tempo'],
  'rhythm.unknown': ['Unknown', 'Desconocida'],
  'rhythm.reset': ['Back to automatic', 'Volver al automático'],
  'rhythm.save': ['Save tempo and key', 'Guardar tempo y tonalidad'],
  'rhythm.from.manual': ['Corrected by hand', 'Corregido a mano'],
  'rhythm.from.tag': ['From the file', 'Del archivo'],
  'rhythm.from.analysis': ['Detected', 'Detectado'],
  'rhythm.from.none': ['Not detected', 'No detectado'],
  'library.rhythm_pending': ['{n} without tempo yet', '{n} sin tempo todavía'],
  'library.filters': ['Tempo and key', 'Tempo y tonalidad'],
  'library.bpm_min': ['BPM from', 'BPM desde'],
  'library.bpm_max': ['BPM to', 'BPM hasta'],
  'library.key_any': ['Any', 'Cualquiera'],
  'library.compatible': ['Include compatible keys', 'Incluir compatibles'],
  'library.filters_clear': ['Clear', 'Quitar filtros'],
```

- [ ] **Paso 4: `TrackFilters.svelte`.**

```svelte
<script module lang="ts">
  export type Filters = {
    bpm_min?: number
    bpm_max?: number
    key?: string
    compatible?: boolean
  }
</script>

<script lang="ts">
  import { lang, t } from '../lib/i18n.svelte'
  import { KEYS, keyName } from '../lib/keys'
  import Field from '../ui/Field.svelte'

  let { filters = $bindable() }: { filters: Filters } = $props()

  // An empty number field is null, which the address must not contain.
  const number = (e: Event) => {
    const value = (e.currentTarget as HTMLInputElement).valueAsNumber
    return Number.isFinite(value) ? value : undefined
  }
</script>

<div class="flex flex-wrap items-end gap-3 border-b border-line p-3">
  <Field label={t('library.bpm_min')} class="w-24">
    <input
      class="input num"
      type="number"
      min="20"
      max="300"
      value={filters.bpm_min ?? ''}
      onchange={(e) => (filters = { ...filters, bpm_min: number(e) })}
    />
  </Field>
  <Field label={t('library.bpm_max')} class="w-24">
    <input
      class="input num"
      type="number"
      min="20"
      max="300"
      value={filters.bpm_max ?? ''}
      onchange={(e) => (filters = { ...filters, bpm_max: number(e) })}
    />
  </Field>
  <Field label={t('track.key')} class="w-44">
    <select
      class="input"
      value={filters.key ?? ''}
      onchange={(e) => (filters = { ...filters, key: e.currentTarget.value || undefined })}
    >
      <option value="">{t('library.key_any')}</option>
      {#each KEYS as code (code)}<option value={code}>{code} · {keyName(code, lang.code)}</option>{/each}
    </select>
  </Field>
  <label class="flex min-h-9 items-center gap-2">
    <input
      type="checkbox"
      disabled={!filters.key}
      checked={!!filters.compatible}
      onchange={(e) => (filters = { ...filters, compatible: e.currentTarget.checked })}
    />
    {t('library.compatible')}
  </label>
  <button class="btn" onclick={() => (filters = {})}>{t('library.filters_clear')}</button>
</div>
```

- [ ] **Paso 5: `TrackRhythm.svelte`.**

```svelte
<script lang="ts">
  import { untrack } from 'svelte'
  import { api, ok, type S } from '../lib/api'
  import { lang, t } from '../lib/i18n.svelte'
  import { KEYS, keyName } from '../lib/keys'
  import { attempt } from '../lib/toast.svelte'
  import Field from '../ui/Field.svelte'

  let {
    track,
    manager,
    onsaved,
  }: { track: S['Track']; manager: boolean; onsaved: (track: S['Track']) => void } = $props()

  let bpm = $state<number | null>(untrack(() => track.tempo.value ?? null))
  let key = $state(untrack(() => track.key.value ?? ''))

  const origin = (v: S['Tempo'] | S['TrackKey']) =>
    t(`rhythm.from.${v.source ?? 'none'}`) + (v.doubtful ? ` (${t('track.doubtful')})` : '')
  const scaled = (by: number) => {
    const value = Math.round((bpm ?? 0) * by * 100) / 100
    return value >= 20 && value <= 300 ? value : null
  }

  const save = (body: S['RhythmEdit']) =>
    attempt(async () => {
      const params = { path: { track: track.id } }
      const saved = await ok(api.PUT('/api/v1/tracks/{track}/rhythm', { params, body }))
      bpm = saved.tempo.value ?? null
      key = saved.key.value ?? ''
      onsaved(saved)
    }, t('saved'))

  function submit(e: SubmitEvent) {
    e.preventDefault()
    // What nobody touched stays automatic.
    save({
      bpm: bpm === (track.tempo.value ?? null) ? track.tempo.manual : bpm,
      key: key === (track.key.value ?? '') ? track.key.manual : key || null,
    })
  }
</script>

<form class="grid gap-3 border-t border-line pt-4" onsubmit={submit}>
  <h3>{t('rhythm.title')}</h3>
  <div class="grid gap-4 sm:grid-cols-2">
    <div class="flex items-start gap-2">
      <Field label={t('track.bpm')} hint={origin(track.tempo)} class="grow">
        <input
          class="input num"
          type="number"
          min="20"
          max="300"
          step="0.01"
          disabled={!manager}
          bind:value={bpm}
        />
      </Field>
      {#if manager}
        {#each [{ by: 0.5, text: '÷2', label: t('rhythm.half') }, { by: 2, text: '×2', label: t('rhythm.double') }] as b (b.by)}
          <button
            type="button"
            class="btn mt-6"
            aria-label={b.label}
            title={b.label}
            disabled={scaled(b.by) == null}
            onclick={() => (bpm = scaled(b.by))}
          >
            {b.text}
          </button>
        {/each}
      {/if}
    </div>
    <Field label={t('track.key')} hint={origin(track.key)}>
      <select class="input" disabled={!manager} bind:value={key}>
        <option value="">{t('rhythm.unknown')}</option>
        {#each KEYS as code (code)}<option value={code}>{code} · {keyName(code, lang.code)}</option>{/each}
      </select>
    </Field>
  </div>
  {#if manager}
    <div class="flex justify-end gap-2">
      <button
        type="button"
        class="btn"
        disabled={track.tempo.manual == null && track.key.manual == null}
        onclick={() => save({ bpm: null, key: null })}
      >
        {t('rhythm.reset')}
      </button>
      <button class="btn btn-primary">{t('rhythm.save')}</button>
    </div>
  {/if}
</form>
```

En `TrackDialog.svelte`, importarlo y ponerlo entre los datos y los puntos de mezcla, antes de `{#if length && points.length}`:

```svelte
  <TrackRhythm
    {track}
    {manager}
    onsaved={(saved) => {
      track = saved
      onsaved()
    }}
  />
```

- [ ] **Paso 6: `Library.svelte`.** Importar `SlidersHorizontal`, `lang` de `i18n.svelte`, `keyName` y `TrackFilters, { type Filters }`. Estado y consulta:

```ts
  let filters = $state.raw<Filters>({})
  let filtering = $state(false)
  const filtered = $derived(
    filters.bpm_min != null || filters.bpm_max != null || filters.key != null,
  )
  const listing = $derived(!view && !search.trim() && !filtered)
```

`listing` reemplaza a la definición actual. En `query`, `...filters,` tras `search,`. En el efecto que carga, `void [view, sort, descending, live.libraryVersion, folder, filters]`. Donde la lista vacía elige su texto, `search || view` pasa a `search || view || filtered`.

Junto a la búsqueda:

```svelte
        <button
          class="icon-btn {filtered ? 'text-accent' : ''}"
          aria-expanded={filtering}
          aria-label={t('library.filters')}
          title={t('library.filters')}
          onclick={() => (filtering = !filtering)}
        >
          <SlidersHorizontal size={18} />
        </button>
```

Después de cerrar esa barra: `{#if filtering}<TrackFilters bind:filters />{/if}`.

Cabeceras tras la de duración:

```svelte
              {@render head('tempo', t('track.bpm'), 'text-right! max-md:hidden')}
              {@render head('key', t('track.key'), 'max-md:hidden')}
```

En las filas de carpetas, dos `<td class="max-md:hidden"></td>` más tras la de duración. En las de canciones, tras la duración:

```svelte
                <td class="num text-right max-md:hidden">
                  {@render detected(
                    track.tempo.value == null ? '–' : String(Math.round(track.tempo.value)),
                    track.tempo.doubtful,
                  )}
                </td>
                <td
                  class="num max-md:hidden"
                  title={track.key.value ? keyName(track.key.value, lang.code) : undefined}
                >
                  {@render detected(track.key.value ?? '–', track.key.doubtful)}
                </td>
```

Con el fragmento, junto a `head`:

```svelte
{#snippet detected(value: string, doubtful: boolean)}
  <span class={doubtful ? 'text-soft' : ''}>
    {value}{#if doubtful}<span aria-hidden="true">?</span>
      <span class="sr-only">({t('track.doubtful')})</span>{/if}
  </span>
{/snippet}
```

En el resumen, tras `library.pending`:

```svelte
          {#if live.library.rhythm_pending}
            · {t('library.rhythm_pending', { n: live.library.rhythm_pending })}{/if}
```

- [ ] **Paso 7: prueba de extremo a extremo**, después de `music is uploaded and analyzed`:

```ts
test('songs are found by tempo and key', async () => {
  await go('Music library')
  await page.getByLabel('Search by title').fill('')
  await button(/^Tone 262/).dblclick()
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('BPM').fill('62')
  await dialog.getByRole('button', { name: 'Twice the tempo' }).click()
  await dialog.getByRole('combobox', { name: 'Key' }).selectOption('8A')
  await dialog.getByRole('button', { name: 'Save tempo and key' }).click()
  await expect(dialog.getByText('Corrected by hand')).toHaveCount(2)
  await dialog.getByRole('button', { name: 'Close' }).click()

  await button('Tempo and key').click()
  await page.getByLabel('BPM from').fill('120')
  await page.getByLabel('BPM to').fill('126')
  await page.getByLabel('BPM to').press('Tab')
  await expect(page.getByRole('row')).toHaveCount(2)
  await expect(page.getByRole('row', { name: /Tone 262/ })).toContainText('124')
  await page.getByRole('combobox', { name: 'Key' }).selectOption('9A')
  await expect(page.getByRole('row', { name: /Tone 262/ })).toHaveCount(0)
  await page.getByLabel('Include compatible keys').check()
  await expect(page.getByRole('row', { name: /Tone 262/ })).toBeVisible()
  await button(/^Clear$/).click()
  await expect(page.getByRole('row')).toHaveCount(7)
  await button('Tempo and key').click()

  await button(/^Tone 262/).dblclick()
  await dialog.getByRole('button', { name: 'Back to automatic' }).click()
  await expect(dialog.getByText('Not detected')).toHaveCount(2)
  await dialog.getByRole('button', { name: 'Close' }).click()
})
```

- [ ] **Paso 8: comprobar.**

```bash
cd web && pnpm run format && pnpm run lint && pnpm run check && pnpm run test && pnpm run build && cd .. && cargo build -p rustycast-server && cd web && pnpm run e2e
```

- [ ] **Paso 9: mirar el panel** en el navegador, en claro y oscuro, a 1440 y 375 píxeles de ancho: columnas alineadas, filtros sin desbordar y uso solo con teclado.
- [ ] **Paso 10: commit.**

```bash
git add web
git commit -m "feat(web): show, filter and correct tempo and key"
```

---

### Tarea 9: documentación y comprobación final

**Files:**
- Modify: `docs/library.md`, `README.md`, `THIRD-PARTY-LICENSES.txt`, este plan

- [ ] **Paso 1: `docs/library.md`**, antes de `## Folders for single stations`:

```markdown
## Tempo and key

Every song from 30 seconds to 10 minutes gets its tempo in beats per minute (BPM) and its musical key. Songs that were in the library before get them in the background, after new ones.

Keys are written as DJs do, with a number from 1 to 12 and a letter: A for minor, B for major. `8A` is A minor and `8B` is C major. Two songs mix well if they have the same code, the same letter and the number before or after, or the same number and the other letter. After 12 comes 1.

- The button next to the search finds songs by tempo and key. **Include compatible keys** adds those that mix well.
- If the file has a tempo or key in its tags, for example from Mixed In Key, Traktor or Rekordbox, that value is used instead of the detected one.
- Detection makes mistakes. Uncertain values have a question mark. The most common mistake is half or twice the tempo: open the song and use **÷2** or **×2**.
- Corrections stay in RustyCast, and no new analysis replaces them. Your files are not changed. **Back to automatic** removes them.
```

- [ ] **Paso 2: `README.md`.** En la lista de funciones, una línea nueva tras **Sound**:

```markdown
- **Tempo and key.** Finds the BPM and the Camelot key of every song, reads those that DJ software left in the tags, and [filters by both](docs/library.md#tempo-and-key).
```

- [ ] **Paso 3: licencias.** `deploy/notices.sh` y `cargo deny check`. `stratum-dsp` aparece en `THIRD-PARTY-LICENSES.txt`.
- [ ] **Paso 4: migración.** `git fetch && git ls-tree origin/main crates/rustycast-store/src/`. Si ya hay `v6.sql`, aplicar la regla de las restricciones globales.
- [ ] **Paso 5: todo.**

```bash
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

```bash
cd web && pnpm run lint && pnpm run check && pnpm run test && pnpm run e2e
```

- [ ] **Paso 6: prueba real.** Copia de una biblioteca de la versión 0.5 con una estación sonando: arranca, conserva cues y playlists, completa BPM y tonalidad, y la emisión no se corta. Anotar memoria máxima, tiempo por canción y equipo en **Medición**. Sin una Raspberry Pi 4, anotar que no se probó ahí.
- [ ] **Paso 7: commit.**

```bash
git add README.md docs THIRD-PARTY-LICENSES.txt
git commit -m "docs: tempo and key"
```

## Medición

Se completa en las tareas 3 y 9.

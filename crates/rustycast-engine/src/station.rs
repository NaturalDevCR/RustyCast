//! A running station: the audio thread and the handle the rest of the program uses.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use bytes::Bytes;
use rustycast_dsp::{DspSettings, Meters, Spectrum};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, watch};

use crate::encode::{EncodeError, Encoder, FlacEncoder, Mp3Encoder, OpusEncoder, PcmEncoder};
use crate::master::{Master, Wanted};
use crate::mixer::{Mixer, Mixing};
use crate::{
    BLOCK_FRAMES, BLOCK_SAMPLES, HlsSegmenter, Hub, MixerEvent, Packet, TrackRequest, TrackSource,
    lock, secs_to_frames,
};

const BLOCK_TIME: Duration = Duration::from_micros(BLOCK_FRAMES as u64 * 1_000_000 / 48_000);
/// After a longer interruption, such as a suspended machine, the clock starts over.
const MAX_LAG: Duration = Duration::from_secs(2);
/// Several blocks, in case the machine is busy.
const SNAPSHOT_TIMEOUT: Duration = Duration::from_millis(250);
const BLOCKS_PER_METER: u32 = 5;
const BLOCKS_PER_SPECTRUM: u32 = 3;
const SILENCE_ALERT_BLOCKS: u32 = 50 * 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "format", rename_all = "snake_case")]
pub enum Format {
    Mp3 { bitrate: u32 },
    Opus { bitrate: u32 },
    Flac,
}

impl Format {
    pub fn mime(&self) -> &'static str {
        match self {
            Format::Mp3 { .. } => "audio/mpeg",
            Format::Opus { .. } => "audio/ogg; codecs=opus",
            Format::Flac => "audio/flac",
        }
    }

    pub fn encoder(&self) -> Result<Box<dyn Encoder>, EncodeError> {
        Ok(match *self {
            Format::Mp3 { bitrate } => Box::new(Mp3Encoder::new(bitrate)?),
            Format::Opus { bitrate } => Box::new(OpusEncoder::new(bitrate)?),
            Format::Flac => Box::new(FlacEncoder::new()?),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct OutputConfig {
    /// Last part of the address.
    pub id: String,
    #[serde(flatten)]
    pub format: Format,
}

#[derive(Clone, Debug)]
pub struct StationConfig {
    pub name: String,
    pub outputs: Vec<OutputConfig>,
    /// Also offer the MP3 outputs as HLS.
    pub hls: bool,
    /// Provide raw audio for Snapcast.
    pub pcm: Option<crate::encode::PcmDepth>,
    pub crossfade_secs: f64,
    /// Match the beats of songs that fit together.
    pub beat_match: bool,
    pub bass_swap: bool,
    pub dsp: DspSettings,
    /// Volume after all processing, from 0 to 1.
    pub volume: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StationState {
    #[default]
    Starting,
    Playing,
    /// Running, but there is nothing to play.
    Idle,
    /// Silent on purpose.
    Paused,
    Stopped,
}

#[derive(Clone, Debug, Default)]
pub struct NowPlaying {
    pub state: StationState,
    pub track: Option<Arc<TrackRequest>>,
    /// Position in the file, updated several times per second.
    pub position: f64,
}

#[derive(Clone, Debug)]
pub enum StationEvent {
    Mixer(MixerEvent),
    State(StationState),
    /// The audio thread crashed and was started again.
    Restarted,
}

/// What is on air between two blocks, with everything that the processing remembers.
#[derive(Clone)]
pub struct Snapshot {
    pub(crate) master: Arc<Master>,
    /// Of the track request.
    pub(crate) track: i64,
    /// In the file, in seconds.
    pub(crate) position: f64,
    /// Nothing but this track is heard, at its own speed.
    pub(crate) steady: bool,
}

impl Snapshot {
    /// The id of the request on air.
    pub fn track(&self) -> i64 {
        self.track
    }
}

pub(crate) fn crossfade_frames(secs: f64) -> u64 {
    secs_to_frames(secs.clamp(0.0, 12.0))
}

struct Output {
    config: OutputConfig,
    hub: Hub,
    hls: Option<HlsSegmenter>,
    header: Bytes,
}

pub struct Station {
    pub name: String,
    outputs: Vec<Output>,
    pcm: Option<(Hub, crate::encode::PcmDepth)>,
    skip: AtomicBool,
    /// Choose the next track again.
    refresh: AtomicBool,
    mixing: Arc<Mixing>,
    dsp: Mutex<Wanted>,
    /// Previews that want to go on from what is on air.
    snapshots: Mutex<Vec<mpsc::Sender<Snapshot>>>,
    volume: AtomicU32,
    paused: AtomicBool,
    stop: AtomicBool,
    now: watch::Sender<NowPlaying>,
    meters: watch::Sender<Meters>,
    spectrum: watch::Sender<Spectrum>,
    events: broadcast::Sender<StationEvent>,
    thread: Mutex<Option<thread::JoinHandle<()>>>,
}

impl Station {
    pub fn start(
        config: StationConfig,
        source: Box<dyn TrackSource>,
    ) -> Result<Arc<Self>, EncodeError> {
        let mut outputs = Vec::new();
        for output in config.outputs {
            // Also makes sure that the settings are possible before anything starts.
            let header = output.format.encoder()?.header();
            let hls =
                (config.hls && matches!(output.format, Format::Mp3 { .. })).then(HlsSegmenter::new);
            outputs.push(Output { hub: Hub::new(3.0, hls.is_some()), config: output, hls, header });
        }
        let station = Arc::new(Self {
            name: config.name,
            outputs,
            // A burst would delay Snapcast, and it does its own buffering.
            pcm: config.pcm.map(|depth| (Hub::new(0.0, false), depth)),
            skip: AtomicBool::new(false),
            refresh: AtomicBool::new(false),
            mixing: Arc::new(Mixing {
                crossfade: AtomicU64::new(crossfade_frames(config.crossfade_secs)),
                beats: AtomicBool::new(config.beat_match),
                bass_swap: AtomicBool::new(config.bass_swap),
                jump: false,
            }),
            dsp: Mutex::new((config.dsp, None)),
            snapshots: Mutex::default(),
            volume: AtomicU32::new(config.volume.clamp(0.0, 1.0).to_bits()),
            paused: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            now: watch::Sender::new(NowPlaying::default()),
            meters: watch::Sender::new(Meters::default()),
            spectrum: watch::Sender::new(Spectrum::default()),
            events: broadcast::Sender::new(256),
            thread: Mutex::default(),
        });
        let running = station.clone();
        let thread = thread::Builder::new()
            .name("rc-station".into())
            .spawn(move || running.supervise(source))
            .map_err(|e| EncodeError { codec: "station", reason: e.to_string() })?;
        *lock(&station.thread) = Some(thread);
        Ok(station)
    }

    fn output(&self, id: &str) -> Option<&Output> {
        self.outputs.iter().find(|o| o.config.id == id)
    }

    pub fn outputs(&self) -> impl Iterator<Item = &OutputConfig> {
        self.outputs.iter().map(|o| &o.config)
    }

    pub fn hub(&self, output: &str) -> Option<(&Hub, Format, Bytes)> {
        self.output(output).map(|o| (&o.hub, o.config.format, o.header.clone()))
    }

    pub fn hls(&self, output: &str) -> Option<&HlsSegmenter> {
        self.output(output)?.hls.as_ref()
    }

    pub fn has_hls(&self) -> bool {
        self.outputs.iter().any(|o| o.hls.is_some())
    }

    pub fn pcm(&self) -> Option<&Hub> {
        self.pcm.as_ref().map(|(hub, _)| hub)
    }

    pub fn now(&self) -> watch::Receiver<NowPlaying> {
        self.now.subscribe()
    }

    pub fn meters(&self) -> watch::Receiver<Meters> {
        self.meters.subscribe()
    }

    /// About 17 times per second. It is only computed while a receiver exists.
    pub fn spectrum(&self) -> watch::Receiver<Spectrum> {
        self.spectrum.subscribe()
    }

    pub fn events(&self) -> broadcast::Receiver<StationEvent> {
        self.events.subscribe()
    }

    pub fn dsp(&self) -> DspSettings {
        lock(&self.dsp).0
    }

    /// Takes effect within milliseconds. The settings must have been validated.
    pub fn set_dsp(&self, settings: DspSettings) {
        *lock(&self.dsp) = (settings, Some(0.0));
    }

    /// Changes the sound gradually. The settings must have been validated.
    pub fn fade_dsp(&self, settings: DspSettings, secs: f32) {
        *lock(&self.dsp) = (settings, Some(secs));
    }

    /// Copies the state of the sound without touching it. `None` if nothing is on air.
    /// Waits for the next block, so this is not for async code.
    pub fn snapshot(&self) -> Option<Snapshot> {
        let (sender, answer) = mpsc::channel();
        lock(&self.snapshots).push(sender);
        answer.recv_timeout(SNAPSHOT_TIMEOUT).ok()
    }

    /// Runs on the audio thread. It never waits for anybody, and copies a few kilobytes at most
    /// once per request.
    fn answer_snapshots(&self, mixer: &Mixer, master: &mut Master) {
        let Ok(mut waiting) = self.snapshots.try_lock() else { return };
        if waiting.is_empty() {
            return;
        }
        if let Some((track, position, steady)) = mixer.on_air() {
            let master = Arc::new(master.copy_state());
            let snapshot = Snapshot { master, track, position, steady };
            for sender in waiting.iter() {
                let _ = sender.send(snapshot.clone());
            }
        }
        waiting.clear();
    }

    pub fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Ordering::Relaxed))
    }

    pub fn set_volume(&self, volume: f32) {
        self.volume.store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    /// Goes to the next track. With `requeue` the choice is made anew.
    pub fn skip(&self, requeue: bool) {
        self.refresh.fetch_or(requeue, Ordering::AcqRel);
        self.skip.store(true, Ordering::Release);
    }

    /// Call this when something that influences the choice of the next track has changed.
    pub fn refresh(&self) {
        self.refresh.store(true, Ordering::Release);
    }

    /// How the next songs follow each other.
    pub fn set_mixing(&self, crossfade_secs: f64, beat_match: bool, bass_swap: bool) {
        self.mixing.crossfade.store(crossfade_frames(crossfade_secs), Ordering::Relaxed);
        self.mixing.beats.store(beat_match, Ordering::Relaxed);
        self.mixing.bass_swap.store(bass_swap, Ordering::Relaxed);
    }

    /// Fades out and stays silent; listeners remain connected.
    pub fn pause(&self) {
        self.paused.store(true, Ordering::Release);
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::Release);
    }

    /// Ends the audio thread and waits for it.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = lock(&self.thread).take()
            && thread.thread().id() != thread::current().id()
        {
            let _ = thread.join();
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    fn set_state(&self, state: StationState) {
        let changed = self.now.send_if_modified(|now| {
            let changed = now.state != state;
            now.state = state;
            if state != StationState::Playing {
                now.track = None;
                now.position = 0.0;
            }
            changed
        });
        if changed {
            let _ = self.events.send(StationEvent::State(state));
        }
    }

    fn supervise(&self, source: Box<dyn TrackSource>) {
        let source = Arc::new(Mutex::new(source));
        while !self.is_stopped() {
            let run = AssertUnwindSafe(|| self.run(source.clone()));
            if catch_unwind(run).is_err() && !self.is_stopped() {
                tracing::error!(
                    station = self.name,
                    "the audio thread crashed and is being restarted"
                );
                let _ = self.events.send(StationEvent::Restarted);
                thread::sleep(Duration::from_secs(1));
            }
        }
        self.set_state(StationState::Stopped);
    }

    fn run(&self, source: Arc<Mutex<Box<dyn TrackSource>>>) {
        let mut mixer = Mixer::new(source, self.mixing.clone());
        let mut master = Master::new(self.dsp(), self.volume());
        let mut encoders: Vec<Option<Box<dyn Encoder>>> =
            self.outputs.iter().map(|_| None).collect();
        let mut pcm_encoder = PcmEncoder::default();
        let mut block = vec![0.0f32; BLOCK_SAMPLES];
        let mut packets: Vec<Packet> = Vec::new();
        let mut events = Vec::new();
        let mut counter = 0u32;
        let mut idle_blocks = 0u32;
        let mut due = Instant::now();

        while !self.is_stopped() {
            if self.skip.swap(false, Ordering::AcqRel) {
                mixer.skip(self.refresh.swap(false, Ordering::AcqRel));
            } else if self.refresh.swap(false, Ordering::AcqRel) {
                mixer.refresh();
            }
            let paused = self.paused.load(Ordering::Acquire);
            if paused {
                mixer.pause(&mut events);
            } else {
                mixer.resume();
            }
            master.adopt(&mut lock(&self.dsp));

            mixer.render(&mut block, &mut events, master.chain.settings());
            for event in events.drain(..) {
                if let MixerEvent::Started { track } = &event {
                    self.now.send_modify(|now| {
                        now.track = Some(track.clone());
                        now.position = track.cue_in;
                    });
                }
                let _ = self.events.send(StationEvent::Mixer(event));
            }

            let watched = self.spectrum.receiver_count() > 0;
            master.chain.analyze(watched);
            master.process(&mut block, self.volume());
            self.answer_snapshots(&mixer, &mut master);

            for (output, encoder) in self.outputs.iter().zip(&mut encoders) {
                if !output.hub.is_active() {
                    *encoder = None;
                    continue;
                }
                let result = match encoder {
                    Some(e) => e.encode(&block, &mut packets),
                    None => output
                        .config
                        .format
                        .encoder()
                        .and_then(|e| encoder.insert(e).encode(&block, &mut packets)),
                };
                if let Err(e) = result {
                    tracing::error!(station = self.name, output = output.config.id, "{e}");
                    *encoder = None;
                }
                for packet in packets.drain(..) {
                    if let Some(hls) = &output.hls {
                        hls.push(&packet);
                    }
                    output.hub.publish(packet);
                }
            }
            if let Some((hub, depth)) = &self.pcm
                && hub.is_active()
            {
                pcm_encoder.depth = *depth;
                pcm_encoder.dither = master.chain.settings().pcm_dither;
                let _ = pcm_encoder.encode(&block, &mut packets);
                packets.drain(..).for_each(|p| hub.publish(p));
            }

            counter = counter.wrapping_add(1);
            if watched
                && counter.is_multiple_of(BLOCKS_PER_SPECTRUM)
                && let Some(spectrum) = master.chain.spectrum()
            {
                self.spectrum.send_replace(spectrum);
            }
            if counter.is_multiple_of(BLOCKS_PER_METER) {
                self.meters.send_replace(master.chain.take_meters());
                match mixer.current() {
                    Some((_, position)) => {
                        idle_blocks = 0;
                        self.set_state(StationState::Playing);
                        self.now.send_modify(|now| now.position = position);
                    }
                    None if paused => self.set_state(StationState::Paused),
                    None => {
                        // A short gap between two tracks is not worth an alarm.
                        idle_blocks += BLOCKS_PER_METER;
                        if idle_blocks >= SILENCE_ALERT_BLOCKS {
                            self.set_state(StationState::Idle);
                        }
                    }
                }
            }

            due += BLOCK_TIME;
            let now = Instant::now();
            if due > now {
                thread::sleep(due - now);
            } else if now - due > MAX_LAG {
                tracing::warn!(station = self.name, "audio fell behind by {:?}", now - due);
                due = now;
            }
        }
    }
}

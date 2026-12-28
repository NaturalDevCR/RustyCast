//! Runs a real station in real time.

use std::time::Duration;

use rustycast_dsp::{DspSettings, Preset};
use rustycast_engine::*;

fn folder_with_music() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for n in 0..3u32 {
        let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0".to_vec();
        wav.extend(48_000u32.to_le_bytes());
        wav.extend(192_000u32.to_le_bytes());
        wav.extend(b"\x04\0\x10\0data");
        let samples = 48_000 * 20;
        wav.extend((samples * 4u32).to_le_bytes());
        for i in 0..samples {
            let x = (i as f32 * 0.05 * (n + 1) as f32).sin() * 12_000.0;
            wav.extend([(x as i16).to_le_bytes(); 2].concat());
        }
        std::fs::write(dir.path().join(format!("Artist - Track {n}.wav")), wav).unwrap();
    }
    dir
}

fn config() -> StationConfig {
    StationConfig {
        name: "Test".into(),
        outputs: vec![
            OutputConfig { id: "mp3".into(), format: Format::Mp3 { bitrate: 128 } },
            OutputConfig { id: "opus".into(), format: Format::Opus { bitrate: 96 } },
        ],
        hls: true,
        pcm: true,
        crossfade_secs: 2.0,
        beat_match: false,
        bass_swap: false,
        dsp: DspSettings::default(),
        volume: 1.0,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_station_plays_reacts_and_stops() {
    let music = folder_with_music();
    let station = Station::start(config(), Box::new(FolderSource::new(music.path()))).unwrap();
    let mut events = station.events();
    let mut now = station.now();
    now.wait_for(|n| n.state == StationState::Playing).await.unwrap();
    let first = now.borrow().track.clone().unwrap();
    assert_eq!(first.artist.as_deref(), Some("Artist"));

    let mut pcm = station.pcm().unwrap().subscribe();
    let mut opus = station.hub("opus").unwrap().0.subscribe();
    let (mut frames, mut peak) = (0u64, 0i16);
    let clock = std::time::Instant::now();
    while frames < 96_000 {
        let packet = pcm.live.recv().await.unwrap();
        frames += packet.frames as u64;
        let samples = packet.data.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]));
        peak = peak.max(samples.map(i16::saturating_abs).max().unwrap());
    }
    let secs = clock.elapsed().as_secs_f64();
    assert!((secs - 2.0).abs() < 0.25, "2 s of audio took {secs} s");
    assert!(peak > 5_000 && peak < 30_000, "peak {peak}");
    assert_eq!(opus.live.try_recv().unwrap().frames, 960);

    // Outputs without HLS start on demand; those with HLS always have a burst ready.
    let burst = station.hub("mp3").unwrap().0.subscribe().burst;
    let burst: u32 = burst.iter().map(|p| p.frames).sum();
    assert!(burst > 48_000, "burst of {burst} frames");

    station.set_dsp(DspSettings::preset(Preset::Bar));
    assert_eq!(station.dsp(), DspSettings::preset(Preset::Bar));
    station.skip(false);
    now.wait_for(|n| n.track.as_ref().is_some_and(|t| t.path != first.path)).await.unwrap();

    station.pause();
    now.wait_for(|n| n.state == StationState::Paused).await.unwrap();
    station.resume();
    now.wait_for(|n| n.state == StationState::Playing).await.unwrap();

    station.set_volume(0.0);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut pcm = station.pcm().unwrap().subscribe();
    assert!(pcm.live.recv().await.unwrap().data.iter().all(|b| *b == 0));

    station.stop();
    assert_eq!(now.borrow().state, StationState::Stopped);
    let mut skipped = false;
    while let Ok(event) = events.try_recv() {
        skipped |= matches!(
            event,
            StationEvent::Mixer(MixerEvent::Ended { reason: EndReason::Skipped, .. })
        );
    }
    assert!(skipped);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_sound_changes_gradually() {
    let music = folder_with_music();
    let mut plain = DspSettings::default();
    plain.agc.enabled = false;
    let config = StationConfig { dsp: plain, ..config() };
    let station = Station::start(config, Box::new(FolderSource::new(music.path()))).unwrap();
    station.now().wait_for(|n| n.state == StationState::Playing).await.unwrap();
    let mut spectrum = station.spectrum();
    spectrum.changed().await.unwrap();
    assert_eq!(spectrum.borrow().output.len(), rustycast_dsp::SPECTRUM_BANDS);

    let mut pcm = station.pcm().unwrap().subscribe();
    let mut quiet = plain;
    quiet.limiter.drive_db = -12.0;
    station.fade_dsp(quiet, 1.0);
    let mut levels = Vec::new();
    while levels.len() < 16 {
        let mut block = Vec::new();
        while block.len() < 9_600 {
            let data = pcm.live.recv().await.unwrap().data;
            block.extend(data.chunks_exact(4).map(|b| i16::from_le_bytes([b[0], b[1]]) as f64));
        }
        let mean = block.iter().map(|x| x * x).sum::<f64>() / block.len() as f64;
        levels.push(10.0 * mean.log10());
    }
    let (first, last) = (levels[0], levels[15]);
    assert!((first - last - 11.0).abs() < 1.8, "{levels:?}");
    // No step is large, unlike with an immediate change.
    assert!(levels.windows(2).all(|w| w[1] - w[0] < 0.3 && w[0] - w[1] < 5.0), "{levels:?}");
    assert!(levels[2] < first - 0.5 && levels[2] > last + 3.0, "{levels:?}");
    station.stop();
}

struct Crashing(u32);

impl TrackSource for Crashing {
    fn next_track(&mut self) -> Option<TrackRequest> {
        self.0 += 1;
        if self.0 == 1 {
            panic!("simulated defect");
        }
        None
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crash_in_the_source_is_survived() {
    let station = Station::start(config(), Box::new(Crashing(0))).unwrap();
    let mut now = station.now();
    let wait = now.wait_for(|n| n.state == StationState::Idle);
    tokio::time::timeout(Duration::from_secs(10), wait).await.unwrap().unwrap();
    station.stop();
}

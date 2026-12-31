//! Encodes a tone, joins the stream half way like a real listener, and decodes it again.

use std::f32::consts::PI;

use rustycast_engine::encode::*;
use rustycast_engine::{BLOCK_FRAMES, Format, Packet};
use rustycast_media::Decoder;

fn tone_packets(encoder: &mut dyn Encoder, secs: usize) -> Vec<Packet> {
    let mut packets = Vec::new();
    for b in 0..secs * 50 {
        let block: Vec<f32> = (0..BLOCK_FRAMES)
            .flat_map(|i| {
                let t = (b * BLOCK_FRAMES + i) as f32 / 48_000.0;
                [0.5 * (2.0 * PI * 1000.0 * t).sin(), 0.25 * (2.0 * PI * 2000.0 * t).sin()]
            })
            .collect();
        encoder.encode(&block, &mut packets).unwrap();
    }
    packets
}

fn decode(name: &str, data: &[u8]) -> Vec<f32> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, data).unwrap();
    let mut decoder = Decoder::open(&path).unwrap();
    let mut out = Vec::new();
    while decoder.read(&mut out).unwrap() {}
    out
}

fn amplitude(audio: &[f32], channel: usize, freq: f64) -> f64 {
    let x: Vec<f64> =
        audio[96_000..192_000].iter().skip(channel).step_by(2).map(|x| *x as f64).collect();
    let (mut re, mut im) = (0.0, 0.0);
    for (i, v) in x.iter().enumerate() {
        let w = 2.0 * std::f64::consts::PI * freq * i as f64 / 48_000.0;
        re += v * w.cos();
        im += v * w.sin();
    }
    2.0 * (re * re + im * im).sqrt() / x.len() as f64
}

fn check(name: &str, audio: &[f32], secs: f64) {
    let got = audio.len() as f64 / 96_000.0;
    assert!((got - secs).abs() < 0.12, "{name}: {got} s instead of {secs} s");
    for (channel, freq, level) in [(0, 1e3, 0.5), (1, 2e3, 0.25)] {
        let a = amplitude(audio, channel, freq);
        // LAME takes back 5 % at low bitrates, to keep clear of clipping.
        assert!(a / level > 0.94 && a / level < 1.04, "{name}: channel {channel} is at {a}");
    }
}

#[test]
fn mp3_at_every_bitrate() {
    for &bitrate in Mp3Encoder::BITRATES {
        let mut encoder = Mp3Encoder::new(bitrate).unwrap();
        let packets = tone_packets(&mut encoder, 6);
        for p in &packets {
            assert_eq!((p.data[0], p.frames), (0xFF, 1152));
            assert_eq!(p.data.len(), bitrate as usize * 3);
        }
        let stream: Vec<u8> = packets[50..].iter().flat_map(|p| p.data.to_vec()).collect();
        check(
            &format!("{bitrate}.mp3"),
            &decode("a.mp3", &stream),
            (packets.len() - 50) as f64 * 0.024,
        );
    }
    assert!(Mp3Encoder::new(123).is_err());
}

#[test]
fn opus_for_a_late_listener() {
    let mut encoder = OpusEncoder::new(128).unwrap();
    let packets = tone_packets(&mut encoder, 6);
    assert!(packets.iter().all(|p| p.frames == 960));
    let mut muxer = OggOpusMuxer::new(77, "Señal");
    let mut stream = muxer.take().to_vec();
    for chunk in packets[100..].chunks(5) {
        muxer.push(chunk);
        stream.extend(muxer.take());
    }
    check("opus", &decode("a.opus", &stream), 4.0 - 0.08);
    assert!(OpusEncoder::new(1).is_err());
}

#[test]
fn flac_is_lossless_and_joinable() {
    let mut encoder = FlacEncoder::new().unwrap();
    let packets = tone_packets(&mut encoder, 6);
    for start in [0, 25] {
        let mut stream = encoder.header().to_vec();
        packets[start..].iter().for_each(|p| stream.extend(&p.data));
        let audio = decode("a.flac", &stream);
        check("flac", &audio, 6.0 - start as f64 * 0.08);
        // The dither must be the only difference: at most one step of 16 bits plus rounding.
        let skipped = start * 3840;
        let worst = (0..48_000)
            .map(|i| {
                let t = (i + skipped) as f32 / 48_000.0;
                (audio[i * 2] - 0.5 * (2.0 * PI * 1000.0 * t).sin()).abs()
            })
            .fold(0.0, f32::max);
        assert!(worst < 2.0 / 32768.0 + 3e-4, "differs by {worst}");
    }
}

#[test]
fn pcm_matches_the_snapcast_format() {
    let packets = tone_packets(&mut PcmEncoder::default(), 1);
    assert_eq!(packets.len(), 50);
    assert!(packets.iter().all(|p| p.data.len() == 960 * 4));
    let mut quantizer = Quantizer::default();
    assert_eq!(quantizer.quantize(0.0), 0);
    assert_eq!((quantizer.quantize(3.0), quantizer.quantize(-3.0)), (i16::MAX, i16::MIN));
}

#[test]
fn all_formats_can_be_created() {
    for format in [Format::Mp3 { bitrate: 192 }, Format::Opus { bitrate: 96 }, Format::Flac] {
        format.encoder().unwrap();
    }
}

#[test]
fn snapcast_preserves_every_16_bit_value_without_dither() {
    let mut encoder = PcmEncoder::default();
    encoder.dither = false;
    let input: Vec<_> = (i16::MIN..=i16::MAX).map(|x| x as f32 / 32768.).collect();
    let mut packets = Vec::new();
    encoder.encode(&input, &mut packets).unwrap();
    let samples = packets[0].data.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]));
    assert!(samples.eq(i16::MIN..=i16::MAX));
}

#[test]
fn snapcast_24_bit_words_are_signed_right_aligned_and_saturate() {
    let mut encoder = PcmEncoder::default();
    encoder.dither = false;
    encoder.depth = PcmDepth::S24;
    let mut packets = Vec::new();
    let input = [-2., 2., -1., 1., -1. / 8388608., 1. / 8388608., 0., 0.5];
    encoder.encode(&input, &mut packets).unwrap();
    assert_eq!(packets[0].frames, 4);
    let words = packets[0].data.chunks_exact(4).map(|b| i32::from_le_bytes(b.try_into().unwrap()));
    assert!(words.eq([-8388608, 8388607, -8388608, 8388607, -1, 1, 0, 4194304]));
}

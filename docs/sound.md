# Sound

The page **Sound** of a station changes what everybody hears, at once and without a gap. **Save** keeps it. Until then, **Revert** brings back what was saved.

After a restart or update, the station loads the last saved settings. A scheduled preset or a playlist preset can temporarily override them. If you keep adjusting a band while a save is in progress, select **Save** again to keep the newer changes.

![Equalizer](images/sound.webp)

The station applies track gain before mixing. The mixed signal then passes through the high-pass filter, automatic level, equalizer, multiband compressor, stereo image and limiter, in that order. **Bypass effects before limiter** skips the filter through stereo image. Track gain and the limiter have independent switches.

## Hi-Fi · Transparent

Choose **Hi-Fi · Transparent** in **Sound** to disable all these stages and Snapcast dither. This preset applies to every output of the station. Turn individual stages back on as needed and save your own preset. **Neutral** keeps the 30 Hz high-pass filter, automatic level, track gains, limiter and Snapcast dither.

- **Normalize tracks** applies a fixed correction to each analyzed song using the loudness target in station settings. **Manual track gain** applies the extra gain from the track editor. Both switches affect the playing song. **Automatic level** adjusts gain within songs.
- **Limiter** controls both peak protection and drive. With it off, a loud mix can clip when converted to PCM. Watch the output meter, which measures the signal before station volume. Leave headroom for crossfades or turn the limiter on.
- **Snapcast dither** adds low-level noise during conversion to integer PCM. Leave it off to preserve samples at matching precision. [Snapcast bit depth](integrations.md#snapcast) stays fixed when presets change.

For a comparison, play the same file in the same room at matched listening levels. To preserve samples in the body of a 48 kHz stereo PCM song, use station volume 100%, matching or higher PCM precision, and adjust listening volume downstream. RustyCast still decodes audio to 48 kHz stereo. Cue points, the short start fade, crossfades, beat matching and playlist presets still apply. Files at other rates are resampled.

## Equalizer controls

Drag a band to change frequency and gain. Scroll over its handle to change Q. Hold Shift while dragging or scrolling for smaller adjustments. The arrow keys move a focused point. Double-click resets its gain.

## Spectrum

Behind the equalizer you see the music in real time. The filled area is what goes on air, and the line is the signal before the equalizer. The top of the graph is 0 dB and the bottom -84 dB, where each point covers a sixth of an octave. It is only computed while somebody looks at it.

**Spectrum** also controls the four real-time analyzers below the equalizer. Point at a graph to inspect a frequency and the levels of both traces. The horizontal scale is logarithmic, from 20 Hz to 20 kHz. The charts use samples from the server. You can leave local monitoring off.

- **Automatic level** compares the signal after the high-pass filter with the signal entering the EQ. The gain meter shows how many dB the controller adds or removes.
- **Limiter** compares the signal entering the limiter with the final output. The peak meter measures samples in dBFS. The ceiling setting limits true peaks in dBTP. The limiter follows its own switch during global bypass.
- **Stereo image** shows the mid (L+R) and side (L−R) spectra at the limiter input. Both use half the sum or difference. Correlation near +1 means the channels are similar. Negative readings suggest cancellation when summed to mono. Silence has no correlation reading.
- **Multiband compressor** compares the signal leaving the EQ with the compressor output. The colors follow the three crossover frequencies. The reduction meters show how much each band is compressed.

Automatic level and multiband show their internal signals even during global bypass. The stereo and limiter displays follow the bypass mix. Turning off **Spectrum** keeps the numerical meters and drops the spectrum subscription.

## Dynamic bands

A normal band always has the same gain. A dynamic one moves while the music is loud around its frequency. For example, it can soften harsh voices only when they are harsh, or lift the bass only in songs that have some.

Select a band and switch on **Dynamic**:

| Setting | Meaning |
| --- | --- |
| Range | How far the gain moves at most. Negative values turn loud parts down, positive ones turn them up. You can also drag the diamond in the graph. |
| Threshold | The movement begins at this level. The bar below shows the level at the band, with a line at the threshold. |
| Attack | How quickly it reacts. |
| Release | How quickly it returns. |

The solid curve moves with the music, and the dashed one shows the gain without movement. The movement begins softly: 6 dB above the threshold, a range of -6 dB has reached about half.

## Presets

**Save as preset** stores all settings of the page under a name, for all stations. There are three ways to use a preset:

1. **For the station**, with the selector at the top of the page.
2. **By time of day**, in the settings of the station.
3. **For a playlist**, with **Sound** in the settings of the playlist. It applies while songs of that playlist play, and takes precedence over the other two.

Playlists without a preset, requests and songs from the queue use the sound of the station. Short announcements do not change the sound, unless their playlist has a preset. Between two songs, the sound changes gradually during the crossfade.

If you change something on the page while a playlist plays with its own preset, you hear your change until the next song begins.

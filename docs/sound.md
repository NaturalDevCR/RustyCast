# Sound

The page **Sound** of a station changes what everybody hears, at once and without a gap. **Save** keeps it. Until then, **Revert** brings back what was saved.

After a restart or update, the station loads the last saved settings. A scheduled preset or a playlist preset can temporarily override them. If you keep adjusting a band while a save is in progress, select **Save** again to keep the newer changes.

![Equalizer](images/sound.webp)

The parts work in this order: high-pass filter, automatic level, equalizer, multiband compressor, stereo image, limiter. The limiter also protects the signal when everything else is off.

## Spectrum

Behind the equalizer you see the music in real time. The filled area is what goes on air, and the line is the signal before the equalizer. The top of the graph is 0 dB and the bottom -84 dB, where each point covers a sixth of an octave. It is only computed while somebody looks at it.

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

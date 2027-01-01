# Music library

The library shows the folders on the disk. What you change in the panel changes there, and what you copy into the music folder by other means appears in the panel.

## Working with files

It works like the file manager of a computer:

- Double-click a folder to open it, or a track to edit it. One click selects, Shift selects a range, and Ctrl or ⌘ adds single entries. On a phone, tap to open and use the boxes to select.
- Drag tracks and folders to another folder: in the list, in the tree on the left, or in the path at the top. **Undo** takes back the last move.
- Drop files or whole folders from your computer to upload them where you drop them.
- The right mouse button, or the three dots, opens a menu with everything else: rename, add to a playlist, edit details, move to the trash.
- The button with the list icon says how many playlists a song or folder belongs to. Click it to see which ones and why: added by hand, through a folder, or because of rules.
- Folders show the length of all their songs, including those in the folders inside.
- Keys: arrows, Enter, Backspace for the folder above, F2 to rename one file or all selected ones, Delete, Ctrl+A and Ctrl+Z.

Playlists, cue points and history follow a file when it moves. Deleted tracks wait in the trash for 30 days. A folder that also contains other files, such as pictures, cannot be deleted from the panel.

### Renaming many files

Select several tracks and choose **Rename**. The names are made from a format such as `{n} - {artist} - {title}`, and the buttons insert its parts: number, artist, title, album and year. A format needs the number or the title, has up to 200 characters and no `/`. The table shows the new names before anything changes.

- `{n}` numbers the files in the order in which you see them. **First number** says where to start. The numbers have zeros in front and all the same length, at least two digits: `01`, or `001` if they reach 100.
- What a track does not have is left out: without an artist, `{n} - {artist} - {title}` gives `01 - Title`.
- If a name is taken, the file gets a number, such as `Title (2)`. No file is replaced, and the extension stays.
- A file that cannot be renamed shows why, and the others are renamed all the same.
- Only the names of the files change, not title or artist.
- **Undo** brings the old names back. It leaves alone what has changed since then, or whose old name is taken, and says why.

## Listening and details

The headphones next to a song play it in the browser, and no station hears it. The slider at the bottom of the panel moves to any place in the song. With the arrow keys it moves 5 seconds.

Open a song to see its format, bitrate, sampling and channels, next to its length, loudness and size. They come from the file itself. **Lossless** is about the format: a file that was made from an MP3 stays as good as that MP3. Of formats that need FFmpeg, such as WMA, only the name may be known.

Each song can also keep an **Editorial comment** in the library. It stays in SQLite, never touches the audio file, and never appears on the public page. Use **Import comments** (or `rustycast import-comments <file.csv>`) to preview and import editorial comments from a CSV with track ID, artist, title and comment columns; existing comments are kept unless you choose to replace them.

## Votes

The column **Votes** shows how many people like a song and how many do not. It needs a wide window, but is always there in the two views **Liked** and **Disliked**. Votes come from listeners, if the station [lets them rate songs](public-page.md#likes-and-dislikes), and from operators, managers and administrators, who vote with the same two buttons here or under **On air**. Everybody has one vote for a song.

**Disliked** starts with the songs that have the most votes against them after subtracting those in favor. Listen to them there, choose several with the boxes, and move them to the trash if you want. RustyCast never removes a song because of its votes. Votes only affect rotation if you [enable them in Auto-DJ planning](#auto-dj-planning).

## The songs of a playlist

Open a playlist to work with its songs. The headphones play one, and the three dots or the right mouse button show everything else. Use the boxes to do the same with several.

- **Remove from this playlist** leaves the file alone. It also works for songs that come from a folder or fulfil the rules: they wait under **Removed songs**, from where they can come back.
- **Move to another playlist** adds the songs there and removes them here.
- **Move to another folder** moves the files. Songs that are in the playlist because of their folder leave it if the new folder does not belong to it.
- **Move to the trash** takes the songs away from all stations. They can be restored for 30 days.

A playlist can get more hours in the schedule than it has music for. RustyCast then says how long it lasts and asks first, because its songs will repeat. It compares the hours of the day on which the playlist plays most. Announcements that play every so many songs or minutes are not checked.

## Splitting a recording into songs

An album or a concert in one long file can become single songs. Open the menu of the file and choose **Split into songs**. RustyCast listens to the recording once, looks for the songs and shows what it found. Nothing changes in the library until you choose **Cut**.

It needs FFmpeg. The [download module](downloads.md) and the Docker image `latest-ffmpeg` bring it along; elsewhere, install the package `ffmpeg`.

### How the songs are found

| Way | Good for |
|---|---|
| **Automatic** | Tries chapters, then the times in the description, then silence |
| **Chapters** | Files that have them, such as `.m4b`, `.m4a` or `.opus` |
| **List with times** | A list such as `3:45 Artist - Title`, one line per song, pasted from a video or a cover |
| **Silence between songs** | Albums. Mixes and concerts without pauses need a list |
| **Every few minutes** | Programs and long recordings that only have to become shorter |

If silence finds too many cuts, ask for a longer silence or a longer song. If it finds too few, as with records that crackle, use a lower number in **Quieter than the music**.

### Reviewing the parts

- Click the waveform to listen. Drag a cut to move it, or select it and use the arrow keys: 0.1 seconds per key, 1 second with Shift. Enter plays from 5 seconds before the cut, and Delete removes it. The times in the list can be written as well.
- Every part can be cut in two or joined with the next one, and needs at least 5 seconds. Parts without a check mark are left out.
- **Swap artist and title** helps with lists that name the title first.
- Songs that the library has already are marked and not chosen.
- Changes are saved at once, so you can go on later or on another device. **Split** at the top of the library lists everything that waits. What nobody finishes is discarded after 30 days.

### What you get

- With **Original**, the sound is copied without losing quality where the format allows it. Lossless recordings become FLAC.
- The file names follow the same format as when you [rename many files](#renaming-many-files). The number also goes into the tags, together with album, genre and year.
- If one song cannot be cut, none is added.
- **Replace the original** puts the songs in its place in all playlists, in order, and moves the original to the trash. If you restore it from there, it does not return to the playlists.

## Analysis

Every new song is analyzed once: loudness, where it begins and ends, duplicates, and tempo, key and energy. While there is something to do, a line below the title of the library shows how many songs are ready. Click it to see roughly how long the rest takes and which files are being read. New songs come first. After an upgrade, existing songs remain playable with their current values while RustyCast updates the musical analysis in the background. Closing the page does not stop the analysis, and it goes on after a restart.

It uses a quarter of the processor cores, so that the stations are not disturbed. `RUSTYCAST_ANALYSIS_THREADS` sets another number, which helps with a large library.

## Tempo and key

Songs from 30 seconds to 10 minutes get their tempo in beats per minute (BPM) and their musical key. Those without a clear beat or key may stay empty. Songs that were in the library before get them in the background, after new ones.

Keys are written as DJs do, with a number from 1 to 12 and a letter: A for minor, B for major. `8A` is A minor and `8B` is C major. Two songs mix well if they have the same code, the same letter and the number before or after, or the same number and the other letter. After 12 comes 1.

- The button next to the search finds songs by tempo, key and [mood](#moods). **Include compatible keys** adds those that mix well.
- If the file has a tempo or key in its tags, for example from Mixed In Key, Traktor or Rekordbox, that value is used instead of the detected one.
- Detection makes mistakes. Uncertain values have a question mark. The most common mistake is half or twice the tempo: open the song and use **÷2** or **×2**.
- Corrections stay in RustyCast, and no new analysis replaces them. Your files are not changed. **Back to automatic** removes them.

### Energy

The upgrade extends the song structure table and refreshes the automatic analysis. Keep a [database backup](installation.md#backups) from before the upgrade if you may need to go back. Refreshing the analysis of a large library can take time and use extra CPU, even with smart starts turned off. Voice detection runs locally with the bundled YAMNet model.

Energy runs from 1 for a very calm song to 10. RustyCast measures attacks, treble, peaks, repeated bass pulses and the level of each passage relative to the recording. It combines the whole song with a typical energetic passage to reduce the influence of long fades and brief drops. Increasing the file volume alone should leave the score unchanged.

Open a song to see the first and last 20 seconds rated separately. The chart shows the automatic estimate every four seconds and marks likely vocal passages. Open **Energy profile** for two-second measurements of rhythm, bass, voice, density, level and energy trend. Select a point to listen. A quiet opening can sound very different from the average of the first 20 seconds. Smart starts consider both. Standard analysis measures the first eight seconds of each section. Manual and deep section markers use the local two-second reading. A manual correction to the whole song shifts both ends and the section scores used in scheduling by the same amount. The estimates can still be wrong.

### Moods

Songs can get moods on their own. Choose **Moods** in the library and either add the four examples (Calm, Soft, Lively and Party) or create your own. A mood has:

- **Energy** and **BPM**: the range that a song must be in. Both are optional.
- **Genres that help**: their songs may be up to 2 points outside of the energy, because that number is an estimate. They also count if a song has no energy. Here "House" includes "Deep House". Without a range for the energy, these genres decide alone.
- **Genres that never have it**: their songs are left out.

Songs without a genre are decided by energy and tempo. A song can have several moods. New songs get theirs when they are analyzed, and a change of a mood counts for all songs at once.

- **Corrections.** Open a song and click its moods, or select several songs and use **Correct moods**. Corrections win over the limits, and stay until you choose **Back to automatic**.
- **By hand only.** A mood without energy, tempo and genres is never given automatically. Use this for moods that RustyCast cannot hear. Energy says how intense a song is, not whether it is happy or sad.
- **Where they help.** Filter the library by mood, or fill a playlist with the rule **Mood**. To switch a station between moods, give the playlists a mood in their settings as well, see [Moods](integrations.md#moods).

A mood that a rule of a playlist uses cannot be deleted. Your files are not changed.

### Artist separation and start times

The auto-DJ checks each artist in a collaboration. After “Karol G & Shakira”, the separation applies to both Karol G and Shakira. Commas, ampersands, semicolons and credits such as “feat.” separate names. This can also split a band name that contains one of these marks.

If every eligible song in a playlist would repeat an artist too soon, the auto-DJ prefers the longest gap. For a collaboration, the most recent appearance of any of its artists counts.

The auto-DJ checks the schedule for the expected start of the next track. **Up next** allows for the overlap between songs, including any mix point you set. Jingles play without overlap. The times are estimates.

You can also set a separation in minutes for the same album or genre. Zero turns each rule off. Empty tags are ignored. If there is too little music, the auto-DJ relaxes album and genre first, then artist, title and finally the track itself.

### Auto-DJ planning

In the station settings, **Auto-DJ planning** controls how far ahead the auto-DJ looks when it has a choice. **Up next** shows why a song was selected and how it will come in. A song can fit the tempo, key and energy at the same time. When an energy curve influences the choice, the row shows the energy used for scheduling and the target at the planned start. For example, **Energy 7.2 · Target 7.5 · Tempo and key fit** means the song is close to the target. There is nothing waiting for analysis. Manual queue items, requests and fixed-order lists keep their own reasons.

- **Songs to consider** starts at 5 and goes up to 10. Set it to 1 to choose a single song. With harmonic mixing, beat matching, an active energy curve or an approaching hourly target, the auto-DJ looks for a sequence of compatible songs in the selected playlist. It can save a song that connects two different tempos for later in the round. For large playlists it compares a sample of possible continuations. It only commits to the next song, so the queue, requests and schedule can still change.
- **Energy by time of day** sets a target for each song. For example, a curve from 4 at 20:00 to 8 at 23:00 aims for 6 at 21:30. The station’s time zone applies. A curve can run past midnight or descend. When two curves overlap, the first one wins.
- **Aim for the top of the hour** prefers combinations of lengths that reach the hour with the least delay, accounting for mix points and overlaps. An hourly jingle needs the previous song to finish. Exact timing depends on the available lengths. This option never cuts a song. Existing scheduled interruptions still take precedence.
- **Emergency playlist** is the last resort when the program has no playable songs. A manual playlist of known good files works well. It must belong to the station and be enabled. In an emergency its own schedule and mood are ignored. The station’s closing hours still apply. If the list is empty or unavailable the station can still fall silent.
- **Use ratings in rotation** is off by default. When enabled, eligible songs with at least 5 votes by default get up to 15% more or less weight, according to the balance of votes. You can change the minimum. Votes never remove songs or override the queue, separation rules or fixed order.

### Smart starts

Under **Auto-DJ and playback**, choose how much of a song the auto-DJ can skip during a crossfade.

- **Original** is the default and keeps the usual cue.
- **Conservative** shortens soft intros of at least 12 seconds when there is a clear rise in energy and a confident entry.
- **Smart** can enter on a rhythm change, an instrumental lead-in or a likely verse. By default it follows the previous song’s ending energy and keeps intros that already fit.
- **DJ** gives extra preference to entries with a strong pulse.

The skip limit defaults to 45 seconds and can be set from 0 to 90. The auto-DJ always leaves at least 20 seconds and skips at most 45% of the playable song. It needs a reliable beat and a planned overlap. Manual starts, queued tracks, listener requests, jingles and the first song after a jingle keep their usual starts. A choice applies to one transition and leaves the library cue unchanged.

For songs from 30 seconds to 10 minutes, **Standard** looks for speech, singing and rap locally, then checks the first few vocal entrances again at 120 ms steps. It combines changes in harmony, level and rhythm with the vocal passages. A repeated sung progression is stronger evidence for a chorus than loudness alone. Labels like verse, pre-chorus and bridge are estimates. The percentages indicate the strength of the evidence for tempo, bar, voice and individual sections.

The auto-DJ can choose an earlier downbeat so the first sung line arrives near the end of the actual overlap. A brief spoken tag before the first line still counts when checking for overlapping voices. If there is no convincing entry, the usual cue stays in effect.

**Align musical phrases** favours starts at four-bar boundaries. A lead-in can begin on an earlier downbeat for an aligned verse or chorus. With **Match beats**, it also favours matching phrases at the exit where the tempos allow it. **Avoid overlapping voices** favours entries with enough instrumental space while the previous voice fades. These are estimates. A backing vocal can look like a verse and a quiet singer may go undetected.

Open a song to listen from a section. Managers can mark a verse, rhythm change or chorus at the playhead, or reject an entry. These edits save immediately, can be removed individually and survive a rescan of the same audio. A mark guides the auto-DJ within its usual limits. Use its flag and save to make that start permanent. **Up next** shows the selected section and time when the auto-DJ skips ahead. Use the headphones to [hear it first](#hearing-a-transition-first) without affecting the broadcast.

**Learn from corrections** is off by default. With smart starts enabled, the auto-DJ can adjust its confidence by up to 15 percentage points after corrections on three songs of a similar entry type in the playlist. Five manual energy scores in the same energy range allow an adjustment of up to one point for other songs. Removing the corrections removes their influence. Manual ratings stay intact.

**Deep · experimental** is available after [local model setup](installation.md#optional-deep-analysis). It separates vocals and estimates sections independently. Compare it with Standard on a difficult song. The server saves the results for that recording so you can switch back and forth without repeating the separation. Your corrections apply in both modes. Listen before making a permanent cue, especially with sound effects, spoken intros and backing vocals.

In **Music library**, **Deep analysis complete** lists recordings with a saved model result, even when Standard is active. Look for **Deep ✓** next to the title. **Analyzing now** shows the songs currently being processed. **Deep analysis queue** shows only those still waiting. **Ready for deep analysis** lists eligible recordings without a result or a queue entry. **Excluded from deep analysis** shows otherwise eligible songs skipped by your rules. Each view shows the number of matches across all pages. The library and Modules show the artist, title, path, processing stage, device, threads and elapsed time for each running song. Progress is estimated from completed separation windows and processing stages. The remaining time appears once enough progress has been reported and may change between stages.

To process everything, open the root of **Music library**, choose **Deep analysis of entire library** and confirm. Filters do not limit this action. Inside a folder the button processes that folder and its subfolders. You can also queue selected songs. Managers assigned to particular stations can use their permitted folders or songs.

The queue includes tracks that have completed standard analysis, last 30 seconds to 10 minutes, and have no deep result. An entry already waiting or running is skipped. Workers run at low priority on Linux and reuse loaded models across songs. They retire after 64 jobs or about a minute of inactivity. Successful results become active. Failed tracks keep their previous analysis and can be queued again. Finished results and queued work survive a restart. Interrupted queued tracks start again from the beginning.

In **Administration → Modules → Deep analysis**, choose the [CPU budget and parallel track count](installation.md#optional-deep-analysis) and optionally queue new recordings after standard analysis. The schedule uses whole hours on the server clock. For example, 22 to 6 allows new jobs from 22:00 until just before 06:00. Equal times allow the entire day. Pausing and clearing apply to waiting work, so active songs can finish. The Deep button on an individual song requests immediate analysis, even outside the queue hours.

#### Skipping songs

Open **Administration → Modules → Deep analysis → Deep analysis exclusions**. Choose **Add a library folder** or enter one rule per line. Any match skips the song, regardless of capitalization. Leave a field blank to omit that condition.

| Field | Example | Effect |
| --- | --- | --- |
| Folders and subfolders | `Radio/IDs` | Skip the folder and its descendants. Use the path from the library root. |
| File names or paths | `Radio/intro.mp3` | Skip that specific path. |
| File names or paths | `*jingle*` or `*.wav` | Match file names anywhere in the library. |
| Artists | `Radio*` | Match artist names beginning with Radio. |
| Genres | `Speech` | Match an individual tag, including in a list such as `News, Speech`. |
| Minimum and maximum duration | 60 and 420 | Accept songs from 60 through 420 seconds. The supported range is 30–600 seconds. |

Only `*` acts as a wildcard in files, artists and genres. Folder paths are literal. **Save settings** removes matching waiting jobs and applies the rules to future imports, bulk requests and individual requests. The current song can finish. Saved analyses remain available. If you remove a rule, queue the library again to pick up previously skipped songs.

### Smart transitions

With **Smart** or **DJ** and a crossfade above zero, the auto-DJ considers the entry and the ending together. The crossfade setting limits how long a regular blend can last. A natural ending, an upcoming lyric or a short song may call for less time. Check the second line of the explanation in **Up next**.

| Transition | What to listen for |
| --- | --- |
| Clean handoff | The first track ends sharply. Its last hit and natural pause are preserved, with a brief ramp to avoid a click. |
| On the beat | The outgoing song already fades away. A confident instrumental downbeat can come in at full strength while the old tail fades out. The new kick keeps its bass. |
| Crossfade | One track fades out while the other rises over the available overlap. Where possible the fade finishes just before the new vocal. The row shows the fade duration, beat alignment and bass exchange when used. |

The detector uses the automatic mix point, the measured drop in level and the timing of voices and downbeats. It can move the entry to an earlier instrumental bar or keep the intro to avoid cutting into a lyric. A manually set mix point or end is excluded from automatic ending classification. A manual start always takes precedence. **Original** and **Conservative** keep their previous transition behaviour, including **Quick start** at an unmatched mix point.

Use the headphones to [hear it first](#hearing-a-transition-first). No extra analysis pass or model installation is required for these transitions.

### Mixing with stems

In **Administration → Modules → Deep analysis**, enable **Mix with separated vocals and bass** and save. Both Demucs and Stem Fission Small can prepare songs on CPU. In the library, queue a folder or the entire library to analyze new songs and refresh results that lack stems or used another model. Selecting individual songs with this option enabled rebuilds their stems even if a saved result exists. Queue jobs respect exclusions and preserve a previous choice of Standard analysis. Switch the song to Deep to use its stems. Open a song to see the separator and whether its outro was saved.

Use Smart or DJ entries with a nonzero crossfade. When the singers would overlap and the beats match, the outgoing vocal can fade away over up to three seconds while the accompaniment continues underneath. Both songs make room for each other, so the level stays even. This needs **Match beats** and at least 1.5 seconds before the next singer. With bass exchange enabled the mixer can lower the isolated outgoing bass while the incoming deck uses its usual bass filter. The engine uses only the last 20 seconds of the recording. It falls back to the ordinary transition if the mix is outside that range, if the outgoing tempo is changing, or if the cache is missing or fails validation. Jingles, skips and clean endings keep their usual behavior.

In **Up next**, look for **Isolated vocal fade** or **Isolated bass swap**. Use the headphones to [hear it first](#hearing-a-transition-first). The preview reads the saved stems without running another analysis and says which ones it used. If they are missing or fail validation, it plays the ordinary transition, as the station would.

Each prepared song costs about 7.68 MB (7.68 GB for 1,000 songs) in the data directory under `modules/stems-v1`. Backups omit these files. Turning mixing off leaves them available for later. **Delete cached stems** frees that space and preserves section maps, edits and music. Pause the queue first to prevent new jobs from refilling the cache.

### Hearing a transition first

The headphones in **Up next** play the transition into that song in your browser. The server renders it with the same mixer and sound processing as the broadcast, from about three seconds before the mix to four seconds after the fades. The station keeps playing, and its queue, history and statistics stay as they are.

A bar at the bottom shows when the clip is being prepared, which stems it uses and whether the browser had to step in. Switch between two versions without losing your place:

| Version | What you hear |
| --- | --- |
| On-air sound (default) | The mix after the station’s sound processing: automatic gain, equalizer, multiband compression, stereo width and limiter, in the same order and with the same settings as on air. |
| Mix without DSP | The same mix before that processing. |

Both versions include the gain of each song, the tempo changes, the filters, the stems and the station volume. Differences in level between them are real. If one of them would exceed full scale, both are turned down by the same amount.

The preview uses the sound the station is expected to have at that moment, including your changes to a preset. If a playlist or the schedule brings another preset, you also hear the gradual change from one to the other.

Automatic gain and compression react to what played before. For the next transition, the preview continues from a copy of the processors on air if the station has reached the last stretch of the song. In all other cases it first plays at least 20 seconds of the outgoing song silently so that the processors settle. With a wide and very slow automatic gain, this takes up to 250 seconds of the song, which is enough for every possible setting.

Small differences from the broadcast remain:

- The processors on air have heard everything since the station started. If the outgoing song is shorter than the silent lead-in, a very slow automatic gain may not reach the same level.
- The stream is encoded for listeners afterwards. The preview is uncompressed.
- A gradual change between presets can begin a few milliseconds earlier or later on air.

The plan can still change through skips, queue edits, jingles, schedule changes or new settings. The bar then says **This transition has changed**, and **Render again** plays it as it is planned now.

The server prepares up to two previews at once and stops if you close one early. Each has 45 seconds to finish, and normally takes less than one. In recordings longer than five minutes the server jumps close to the transition instead of decoding everything before it. If a format does not allow an exact jump, or needs FFmpeg, it decodes from the beginning. Clips are not stored. If the server is busy or cannot finish, the panel says so and the browser plays an approximation with the same fade times and bass handoff. It has no station processing or stems, and only one version.

### Songs that fit together

Turn on **Mix by tempo, key and energy** in the settings of a station, under **Auto-DJ and playback**, and its auto-DJ prefers songs that fit the one before. It is off at first.

Playlists, hours, clockwheels, moods and the rules against repetitions decide first which songs may play. Among those, the auto-DJ looks for songs in this order:

1. with a similar tempo and a key that mixes well
2. with a similar tempo
3. with a key that mixes well
4. any other song

Songs that begin about as energetic as the last one ends come first, and among them this order counts. Up to 2 points of difference are fine. Only if there is no such song, the others are considered in the same order. A song without a value for its energy counts as one that fits.

Within the first group that has songs, chance decides, and the weight of the songs in weighted playlists.

- **Tempo difference** says what counts as similar, from 2 to 12 %. Half and twice the tempo fit, too: 70 goes with 140.
- Songs without a tempo or key can still play. They come when nothing better fits, or in turn in a shuffled playlist.
- Playlists in a fixed order, jingles, requests and songs from the queue play as before. The song after a request adapts to the request.
- The more songs a playlist has, the better they fit. In a shuffled playlist every song still plays once before any is repeated, so the last ones of a round may not fit.

The song on air shows its tempo, key and energy below its title. So does **Up next** for the following songs, except on narrow screens.

### Matching beats

With **Swap bass during crossfades**, the bass of the first song gives way to the second around the middle of the overlap. This is optional and works independently of beat matching. It leaves skips, jingles, clean handoffs, direct downbeat entries and fades under 0.2 seconds alone.

Turn on **Match beats** in **Auto-DJ and playback** to align the beats of overlapping songs without changing their pitch. This switch is independent of **Mix by tempo, key and energy** and stays off until you enable it. Updating keeps the station’s existing switch setting. Try an 8-second crossfade as a starting point.

**Beat matching mode** controls how the station finds a transition. It is independent of the start mode that chooses the incoming cue.

| Mode | How it works |
| --- | --- |
| Conservative | Uses the original mix point search. Only the incoming song changes speed. The keys must be compatible. |
| Smart (default) | Keeps the original match whenever it works. Otherwise tries other bars, shorter overlaps and a shared tempo. Allows different keys when the overlapping audio has strong evidence of percussion. |
| DJ | Uses the same audio safeguards as Smart and gives beat alignment more weight in the Auto-DJ’s song selection. |

In Smart and DJ modes, the Auto-DJ checks the actual beat grids for analyzed playlist candidates, including possible continuations. This can favour a song that connects two tempos. Fixed-order lists, requests and songs queued by hand keep their order. The audio engine checks the final pair again before playback.

For example, going from 120 to 132 BPM would require slowing the new song by more than 6%. With enough preparation time, the outgoing song gradually speeds up over 20 seconds and the new one slows down to meet it at about 126 BPM. Both hold that tempo through the overlap. The new song returns to its own tempo over the next 20 seconds. Neither song changes speed by more than 6%. A pair that already worked keeps its original timing and speed changes.

- Both songs need reliable beat grids and known keys. Corrected or tagged tempos must agree with detected beats, allowing half or double tempo.
- When energy is known, the opening and ending must be within two energy points. Clean endings, direct downbeats and voice protection in adaptive start modes still take priority.
- The engine rounds the crossfade to whole beats. It needs at least four beats and checks that corresponding beats stay within 25 ms. Smart and DJ can retry with shorter lengths of 32, 16, 8 or 4 beats. A manual mix point marks the start of a blend. An automatic point marks its end.
- For conflicting keys, the engine checks two-second profiles across both passages. At least one side must have strong rhythmic attacks, bass pulses and low spectral density. Both need very little voice activity. If only one sounds percussive, the overlap is limited to about four seconds. These are estimates. Missing profiles keep the stricter key rule.
- If the engine cannot prepare a safe match, it uses the normal transition. Skips and jingles follow their own timing.

**Up next** shows the expected transition and the reason when the beats cannot align. **Shared tempo** means both songs change speed. Expand **Beats aligned** above the list to compare Conservative, Smart and DJ. Each station saves counts by mode across restarts. Select a mode to see its breakdown without changing playback. Once both Smart and Conservative have a recorded transition, the panel shows the difference in percentage points (Smart minus Conservative). For a fair comparison, use the same fixed-order playlist and crossfade. Earlier versions kept only combined counts in memory, so recording starts with the upgrade. The totals include only live song transitions with matching enabled and a positive crossfade. Skips, jingles and previews do not count.

## Folders for single stations

All stations share all folders at first. To keep music apart, open the menu of a folder and choose **Stations that use it**. The limit also covers the folders inside, and it moves along with the folder.

- Other stations neither play that music nor offer it for requests, even if one of their playlists contains the main folder.
- Users who are limited to other stations do not see the folder. Those who are limited to some stations and create a folder at the top get it for these stations.
- Only administrators, and managers of all stations, can change the limits.

A new station can get a folder of its own right away.

## Dynamic playlists

A playlist can fill itself. Under **Rules** in a playlist, choose what its songs have in common:

| Rule | Example |
|---|---|
| BPM | From 120 to 126 |
| Energy | From 7 to 10, for songs that make people dance |
| Key | 8A, with or without the keys that mix well with it |
| Mood | One or several [moods](#moods) of the library |
| Genre, artist | One or several names, or everything that is not one of them |
| Year | From 1990 to 1999 |
| Folder | Inside or outside of some folders |
| Added to the library | In the last 30 days, or between two dates |

A song belongs to the playlist if it fulfils **all** rules. Within a rule, **one** of the values is enough. To combine groups with "or", use two playlists. Songs from the folders of the playlist and songs that you add by hand are there in any case. To use rules only for a folder, add a rule for the folder instead.

Before you save, the panel shows how many songs fulfil the rules. Afterwards the playlist follows on its own: new songs join when they are analyzed, corrected songs join or leave at once, and songs that become too old for "in the last days" leave within an hour.

- **Missing information.** A song without a tempo, energy, key, genre, artist or year does not fulfil a rule about it. It does fulfil "is not".
- **Genres** are compared completely, so "House" does not include "Deep House". A song with `House; Techno` has both.
- **Artists** are compared without guests: "Shakira feat. Rihanna" counts as Shakira.
- **Tempo, energy and key** are the values that the library shows, also uncertain ones. Corrections by hand count.

A shared playlist uses the rules of the original.

## Sharing a playlist

**Share** in a playlist makes it appear in another station. Both play the same tracks, and changes in the original reach the other one immediately. Hours, weight, order and all other settings are separate. Sharing includes tracks from folders that the other station cannot use by itself.

**Make an independent copy** ends the connection. If the original is deleted, the others also keep a copy. A copy only contains tracks that its station may use.

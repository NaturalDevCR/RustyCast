# Music library

The library shows the folders on the disk. What you change in the panel changes there, and what you copy into the music folder by other means appears in the panel.

## Working with files

It works like the file manager of a computer:

- Double-click a folder to open it, or a track to edit it. One click selects, Shift selects a range, and Ctrl or ⌘ adds single entries. On a phone, tap to open and use the boxes to select.
- Drag tracks and folders to another folder: in the list, in the tree on the left, or in the path at the top. **Undo** takes back the last move.
- Drop files or whole folders from your computer to upload them where you drop them.
- The right mouse button, or the three dots, opens a menu with everything else: rename, add to a playlist, edit details, move to the trash.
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

## Analysis

Every new song is analyzed once: loudness, where it begins and ends, duplicates, and tempo and key. While there is something to do, the library shows how many songs are ready, roughly how long the rest takes and which files are being read. New songs come first. Songs from before version 0.6 that only need tempo and key can be played meanwhile. Closing the page does not stop the analysis, and it goes on after a restart.

It uses a quarter of the processor cores, so that the stations are not disturbed. `RUSTYCAST_ANALYSIS_THREADS` sets another number, which helps with a large library.

## Tempo and key

Songs from 30 seconds to 10 minutes get their tempo in beats per minute (BPM) and their musical key. Those without a clear beat or key may stay empty. Songs that were in the library before get them in the background, after new ones.

Keys are written as DJs do, with a number from 1 to 12 and a letter: A for minor, B for major. `8A` is A minor and `8B` is C major. Two songs mix well if they have the same code, the same letter and the number before or after, or the same number and the other letter. After 12 comes 1.

- The button next to the search finds songs by tempo and key. **Include compatible keys** adds those that mix well.
- If the file has a tempo or key in its tags, for example from Mixed In Key, Traktor or Rekordbox, that value is used instead of the detected one.
- Detection makes mistakes. Uncertain values have a question mark. The most common mistake is half or twice the tempo: open the song and use **÷2** or **×2**.
- Corrections stay in RustyCast, and no new analysis replaces them. Your files are not changed. **Back to automatic** removes them.

## Folders for single stations

All stations share all folders at first. To keep music apart, open the menu of a folder and choose **Stations that use it**. The limit also covers the folders inside, and it moves along with the folder.

- Other stations neither play that music nor offer it for requests, even if one of their playlists contains the main folder.
- Users who are limited to other stations do not see the folder. Those who are limited to some stations and create a folder at the top get it for these stations.
- Only administrators, and managers of all stations, can change the limits.

A new station can get a folder of its own right away.

## Sharing a playlist

**Share** in a playlist makes it appear in another station. Both play the same tracks, and changes in the original reach the other one immediately. Hours, weight, order and all other settings are separate. Sharing includes tracks from folders that the other station cannot use by itself.

**Make an independent copy** ends the connection. If the original is deleted, the others also keep a copy. A copy only contains tracks that its station may use.

# Download module

An optional module that downloads music into the library with [yt-dlp](https://github.com/yt-dlp/yt-dlp), from a link or the name of a song. It also installs the tools for that and keeps them up to date when you ask for it.

The module is not included. Until an administrator installs it, RustyCast asks nobody for versions, and nothing of it runs in the background.

You are responsible for having the rights to the music that you download, and for following the terms of each service.

## Downloading music

Once the module is installed, **Downloads** is in the menu of administrators and managers.

1. Paste a link, or write the name of a song and its artist, and choose **Search**.
2. Choose the songs. Those that are in the library already are marked and not chosen.
3. Choose how to save them, and choose **Download**.

The pencil next to a song corrects its title and artist before the download. The corrected names count for the tags and the name of the file, also after trying again. For songs of Spotify and Deezer, the search on YouTube still uses the names of the catalogue.

**File names** decides how the files are named, with the same parts as when you [rename many files](library.md#renaming-many-files). Unless you change it, it is `{artist} - {title}`. `{n}` is the place among the songs that you chose.

They appear in the library one after the other, with title, artist, album and cover, and are analyzed like all other music. You can close the page meanwhile.

### What works

| Site | Links |
| --- | --- |
| YouTube and YouTube Music | Songs, albums and playlists |
| SoundCloud | Songs, albums and playlists, also the short links of the app |
| [Spotify and Deezer](#spotify-and-deezer) | Songs, albums and playlists. The sound comes from YouTube |
| [Other sites](#other-sites) | Only for administrators, and only if they are allowed |

A search looks in YouTube Music first and then in YouTube. Songs from YouTube Music have better names and covers.

- One link can have up to 2000 songs. A long playlist that cannot be read in a minute is refused.
- Live streams and recordings of more than 4 hours are left out.
- Playlists of SoundCloud do not say the names of their songs. The page guesses them from the address, and the correct ones come with the download.

### Spotify and Deezer

They only tell which songs there are. RustyCast looks for each on YouTube Music, and among the videos of YouTube if it is not there. Title, artist, album and cover are those of Spotify or Deezer.

A song is only taken without asking if the title is the same, an artist is the same, the length differs by no more than 10 seconds, both or none are live, a remix, acoustic, instrumental, karaoke, a cover, recorded again, sped up or slowed down, nobody is named with "with" in only one of them, and they do not name different guests. If YouTube only has something similar, the song waits under **To choose**, with up to 5 candidates. There you can also paste a link of YouTube. The menu shows how many songs wait.

If nothing similar is found, the download fails. **Say where it is** in the history takes a link of YouTube for it.

- Spotify shows the first 100 songs of a playlist to visitors without an account, and RustyCast reads no more than that. The page then says, for example, "100 songs of 340". Albums and shorter playlists are complete. Playlists of Deezer are always complete.
- Private playlists cannot be read, nor those that Spotify makes for one person.
- Short links work as long as the site leads from them to the song. Otherwise, open them in a browser and copy the address from there.

### How they are saved

| Format | What happens |
| --- | --- |
| Original | The sound stays as the site has it: usually Opus on YouTube, and MP3 or AAC on SoundCloud. The best choice for RustyCast |
| MP3, M4A, Opus, OGG | Converted to 128, 192, 256 or 320 kbps, unless the site already has that format with no more than that quality |
| FLAC | Large files that sound no better than the original |

No format sounds better than the original. YouTube has about 130 to 160 kbps, or up to 256 kbps with the cookies of a Premium account, so 320 kbps only makes larger files.

**Folder** is one of the library or a new one. An album or playlist can have a folder of its own inside. **Add to playlist** puts the songs into a playlist of a station as soon as they arrive.

The page remembers your last options, except for the playlist.

### Splitting long recordings

An album or a concert in one video can arrive as single songs. The list shows how many **songs inside** a recording has, if its site says so with chapters or with times in the description. Turn on **Split long recordings into songs** and choose:

| Option | Unless you change it |
| --- | --- |
| Only if longer than | 15 minutes. What is shorter arrives in one piece |
| How | [Automatic](library.md#how-the-songs-are-found): chapters, then the times in the description, then silence |
| Look at the parts first | On: the recording waits until you [approve its parts](library.md#reviewing-the-parts) |
| File names of the parts | Like the other songs of the download. Insert the number to keep the files in order |

- While it waits, the recording is not in the library, so no station plays it. The queue goes on with other songs. **Split** at the top of the page shows how many wait. What nobody approves is deleted after 30 days, and cancelling the download deletes it at once.
- Without looking first, the songs arrive by themselves. RustyCast still asks if it finds no parts or more than 300, or if silence leaves a part of more than 20 minutes. Songs that the library has already are not cut again, but do come into the playlist.
- The names come from the chapters or the list, and go into the tags and the file names. Without an artist there, it is the one of the recording. The place of the song is always in the tags.
- Format, quality, folder and playlist are those of the download. The sound is only converted once, when it is cut.
- The recording counts as downloaded afterwards. If it is wanted again for a playlist, all of its songs are added.
- [Watched playlists](#watching-playlists) have the same option.
- Recordings that wait are in the folder `recordings` of the data folder. They are not part of backups.

### The queue

The queue works off one song after the other, and goes on after a restart of the server. **Pause** starts no more downloads and lets those that have begun finish. Each download can be cancelled, and tried again from the history. **Try all again** only takes those of a group that failed.

Each playlist, album or search is a group. A click on its name collapses it, and this device remembers that. The handle with the six dots changes what is downloaded first: drag a whole group, or a song within its group. A click on the handle offers the same without dragging. What has already begun is not interrupted, and a song that failed still waits for its next attempt. The numbers in file names do not change. If your stations are limited, you only change the order of the groups that you see.

A song counts as already in the library if it came from the same address, or if a track with the same artist and title has nearly the same duration. Live recordings, remixes and other versions count as songs of their own. If you choose such a song all the same, it is downloaded again. A song that arrives while it waits in the queue is not downloaded twice.

What happens after a failure:

| Reason | What the queue does |
| --- | --- |
| The site does not answer, the file is damaged, or there is too little memory | Tries again after 1 and after 5 minutes, after the songs that were not tried yet. If this happens to three songs in a row, the queue rests for 5 minutes at a time, and no song loses its attempts for a day |
| The site wants no more requests from this server | Leaves that site alone for 30 minutes and goes on with others. **Try now** does not wait |
| The site has reached the [limit for an hour](#not-asking-too-much-of-youtube), which is no failure | Leaves that site alone until there is room, and goes on with others |
| There is too little disk space | Pauses until you choose **Continue** |
| The song is private, deleted or needs an account | Goes on with the next one |
| Nothing on YouTube is certainly the song of Spotify or Deezer | Goes on with the next one. See [above](#spotify-and-deezer) |

If three downloads in a row fail because a site has changed or refuses, the panel shows an alert. The first that works ends it.

The history is deleted after the **Days of history** in Administration > Server, like the other histories.

### Watching playlists

A watched playlist downloads the songs that are added to it by themselves. Paste its link, choose **Search** and then **Watch**.

- Choose whether to download the songs that are in it now, or only those that are added later.
- RustyCast looks for new ones every 6 or 12 hours, every day or every week. It can be up to an hour late. **Check now** does not wait.
- Each watched playlist has its own format, quality, file names, folder and playlist of a station. If its songs have a folder of their own, that keeps its name even if the playlist gets another one.
- The names of the files have no `{n}`, because songs are added later. Names that you corrected with the pencil are not used.
- **With a playlist of a station, new songs can go on air without anybody having listened to them.** Only do this with playlists whose owner you trust.

What it does with songs:

- It only adds. A song that leaves the playlist stays in the library.
- It remembers every song that it has seen. What you delete from the library, cancel, or what failed does not come back by itself. You can try it again from the history.
- A song that is in the library already is only added to the playlist of the station.
- Songs of Spotify and Deezer that are not certain wait under **To choose**.

**Watched** shows them all, with the last and the next look. If a playlist is empty or cannot be read, that counts as a mistake, and nothing changes. The next look then is as usual, or in an hour if only the connection failed.

**Incomplete** means that only the first 100 songs of a playlist of Spotify can be read. New ones are usually added at the end, so they can be missed. If you did not want the songs that were in it at the start, those that only come into view later are left out too. Watch a playlist of up to 100 songs, or one of Deezer or YouTube.

A watched playlist acts with the permissions of the account that created it. If that account is deleted, is not a manager any more, or loses the folder or the station, the playlist is paused and says why. An administrator can **take over** any of them. Playlists of other sites can only be watched, changed and checked by administrators.

### Settings

They are under Administration > Modules, and only for administrators.

| Setting | Meaning |
| --- | --- |
| Downloads at the same time | 1 to 4. Each needs up to 350 MB of memory for a moment |
| Seconds between downloads | 0 to 300, at first 10. See below |
| Songs per hour from each site | 0 to 2000, at first 150. 0 is without a limit. See below |
| Allow other sites | See below |

#### Not asking too much of YouTube

YouTube refuses servers that ask for too much. The developers of yt-dlp [say](https://github.com/yt-dlp/yt-dlp/wiki/Extractors) that this happens after about 300 videos in an hour without an account, or about 2000 with one, and advise a break of 5 to 10 seconds between downloads. The settings at first stay below that. If YouTube refuses all the same, use longer breaks, fewer songs per hour and only one download at a time. No setting can promise that it does not happen, because the address of your server counts too.

- **The break** is also made between looking for a song of Spotify or Deezer on YouTube and downloading it, but there it is never longer than 10 seconds.
- **The limit for an hour** counts for each site on its own. Songs of Spotify and Deezer count for YouTube, because they come from there. When it is reached, the page says when the downloads of that site go on, and other sites do not wait. Attempts that failed count too, but not songs that were in the library already. Searches on the page, and reading a link or a watched playlist, neither count nor wait. **Try now** does not get around the limit, and a restart of the server begins a new hour.

If the module was installed with version 0.5.0, it keeps its break, which was 3 seconds unless you changed it. The limit of 150 songs applies after the update.

### Other sites

yt-dlp knows many more sites. If you allow them, administrators can use their links too. The server then opens the addresses that they enter. It refuses those of private networks, but yt-dlp also follows where a site leads. So only use sites that you trust.

### Who can do what

- **Managers** download into the folders that their stations may use, and see the downloads there. A new folder at the top level belongs to their stations.
- **Operators and viewers** do not see the page.
- **API keys** with the role `manager` or `admin` can download too. They have no remembered options and send all of them. They cannot create watched playlists, because those act for an account.

## What it installs

| Tool | From | Used for |
| --- | --- | --- |
| yt-dlp | [yt-dlp/yt-dlp](https://github.com/yt-dlp/yt-dlp/releases), or its [nightly builds](https://github.com/yt-dlp/yt-dlp-nightly-builds/releases) | Reads the sites |
| QuickJS | [quickjs-ng/quickjs](https://github.com/quickjs-ng/quickjs/releases) | yt-dlp needs it for YouTube |
| FFmpeg | [yt-dlp/FFmpeg-Builds](https://github.com/yt-dlp/FFmpeg-Builds/releases), only if the system has none | Converts audio |

The server downloads them from GitHub and compares each file with the SHA-256 checksum that GitHub gives for it. A file that differs is deleted. Then it tries each tool before using it.

Everything is in the folder `modules/downloader` of the data folder: `/var/lib/rustycast/modules/downloader` on Linux, `/data/modules/downloader` in Docker. RustyCast does not use this FFmpeg to play [rare formats](installation.md#rare-formats). Only an FFmpeg of the system does that.

## Requirements

- **Platform:** Linux on x86-64 or 64-bit ARM.
- **Network:** the server must reach GitHub, and YouTube for the test.
- **Data folder:** it must allow programs to run. A disk mounted with `noexec` does not.

### Memory

1 GB is recommended. 512 MB is enough only if nothing else on the server needs much. This much has to be free:

| For | Free memory |
| --- | --- |
| Installing or updating the FFmpeg of the module | about 320 MB |
| Downloading a song from YouTube, or testing YouTube | about 415 MB |

With less, an installation that includes FFmpeg is refused before anything is downloaded. The test of YouTube is only left out, and the panel says so. A download waits and tries again.

**The radio comes first.** If less than 64 MB are left while a tool works, the module ends the tool. Nothing is damaged by this: free some memory and try again.

A real machine with 512 MB has less free than a container with that limit, and may refuse FFmpeg. Install the FFmpeg of the system instead, for example with `sudo apt install ffmpeg`. The test of YouTube needs the same memory either way. For a container of Proxmox, `pct set <ID> -memory 1024` gives it 1 GB.

Two things to know about these numbers:

- Swap does not count as free memory.
- The limit of a container is only seen with cgroup v2, which current systems use. With cgroup v1, the module sees the memory of the whole machine and can use more than the container has.

### Disk

| | With the FFmpeg of the module | With the FFmpeg of the system |
| --- | --- | --- |
| Download | about 100 MB | about 45 MB |
| Free for the first installation | about 1.1 GB | about 0.8 GB |
| Stays in use | about 365 MB | about 100 MB |

The free space includes a reserve of 500 MB that the module does not touch. An update needs free space in the same way, up to about 0.9 GB for FFmpeg. Afterwards the version before stays too: about 95 MB more for yt-dlp and 265 MB for FFmpeg.

The sizes of the tools and the use of memory were measured on ARM64 in containers, in December 2026. They change with new versions.

### Linux and Docker

The installed service needs no changes: the tools work with its restrictions.

In Docker, the image `latest` downloads FFmpeg into the module, and `latest-ffmpeg` uses its own. The module is in the volume of the data folder, so it stays when you update the container. If you change from `latest-ffmpeg` to `latest`, FFmpeg can be missing. **Repair** gets it.

## Installing

Open Administration > Modules and choose **Install**. In our tests with a fast connection it took less than a minute. The radio goes on meanwhile.

At the end the module asks YouTube about one video, without downloading it. If YouTube does not answer, the module is installed all the same, and the page shows a hint.

**Test YouTube** repeats this at any time. YouTube can also refuse because of the address of your server. If you have saved [cookies](#cookies) of YouTube, the test tries again with them after a refusal. So they can solve this: save them and choose **Test YouTube** again.

## Updates

Nothing is updated on its own. Once a day the server asks GitHub for new versions and shows them in the panel. For FFmpeg, which is built almost every day, it only does so if the new one is more than 90 days newer. **Look for new versions** asks at once.

**Update** gets the newest version of one tool, tries it and then uses it. For yt-dlp and QuickJS this includes the test of YouTube. If YouTube does not work with the new version, or there is too little memory to find out, the old one stays in use and the new one waits. **Use … anyway** puts it in use.

**Return to …** brings back the version that was in use before, without a download. Only one is kept.

**Versions of yt-dlp** offers Stable and Nightly. Nightly versions repair problems with YouTube sooner but are tested less. The version in use stays until you choose **Update**. That also goes for returning to Stable, even if its version is older.

An FFmpeg of the system is updated with the system. If you install one later, the module uses it at once, and the FFmpeg of the module stays on the disk until you remove the module.

## Repairing and removing

If a tool is missing or does not work, the page says so and offers **Repair**. It gets the newest version of what is missing or damaged, and leaves the rest as it is. Cookies stay.

**Remove module** cancels the downloads and deletes the tools, the cookies and the settings of the module. Your music stays, and so do the history of downloads and the recordings that wait to be split, which then need the FFmpeg of the system. Watched playlists rest until you install the module again. Do this before you uninstall RustyCast if you keep the data folder, because `rustycast-update --uninstall` leaves everything in it.

## Cookies

Some songs need an account, and sometimes YouTube takes a server for a robot. For this, yt-dlp can use the cookies of an account.

They are only used if a site refuses without them. If the site refuses the server and not only one song, the module uses them from the start for the next 6 hours.

> **Whoever has this file is signed in as the account.** YouTube can also block an account that is used this way, temporarily or forever. Use a secondary account, not your own.

1. Open a private window of the browser, sign in, and export the cookies as a file `cookies.txt` in Netscape format, for example with a browser extension that you trust.
2. Close the window without signing out. Signing out would end the session.
3. Choose the file under Administration > Modules, or paste its content, and choose **Save cookies**.

What happens to them:

- Only cookies of `youtube.com` and `soundcloud.com` are kept. All others in the file are dropped. The file can have up to 1 MB.
- They are in `modules/downloader/cookies.txt` in the data folder. They are not encrypted, but apart from root, only the user of the service can read the file (permissions `0600`).
- The panel never shows them again, only the site, whether there is a session, until when, and when you saved them. They do not appear in the log either.
- Only administrators can save, test and delete them. An API key with the role `admin` can too.

**Test cookies** asks YouTube for a list that only somebody who is signed in has, and says whether YouTube accepts them. There is no such test for SoundCloud.

**Delete cookies** removes them from the server, also when the module needs a repair. The session itself goes on until you end it in the settings of the account.

## Backups

The [backups](installation.md#backups) of RustyCast contain only the database. The tools and the cookies are not in them. A copy of the whole data folder or of the whole machine does contain the cookies, so keep it safe.

- After restoring a backup on another server, the module asks for **Repair**, and you have to save the cookies again.
- **Restoring a backup from before the installation removes the module.** At the next start, the server deletes its folder with the cookies. Install it again afterwards.
- Restoring an older backup on the same server can delete versions of the tools that this backup does not know. The module then asks for **Repair**, which downloads them again.

## Problems

What a failed download means is in [The queue](#the-queue). **Details** shows the words of yt-dlp.

**Details** below a message shows the exact reason, in English.

| Message | What to do |
| --- | --- |
| There is too little memory, or the system stopped a program | The details can say how much has to be free. Stop other programs or give the server more memory. For an installation, the FFmpeg of the system helps too. |
| YouTube could not be tested: there was too little memory | The tools are installed. Free some memory and choose **Test YouTube**. |
| There is too little disk space | The details say how much has to be free. |
| The data folder does not allow programs to run (noexec) | Mount that disk without `noexec`, or [move the data folder](installation.md#settings) to another disk. |
| The download failed | Check that the server reaches GitHub. If the details speak of the number of requests or of a file that is missing at the moment, try again later. |
| The downloaded file is damaged, or the file could not be unpacked | Try again. |
| The files could not be written | Check that the user of the service can write in the data folder. |
| A program took too long | Try again when the server has less to do. If it was the test of YouTube, check the connection. |
| The site wants no more requests from this server | Wait half an hour. If it happens often, [ask less of it](#not-asking-too-much-of-youtube), or save [cookies](#cookies). |
| The site has changed | Look for a new version of yt-dlp, or try Nightly. |
| Spotify or Deezer has changed | Look for a new version of RustyCast. Another version of yt-dlp does not help. |
| Some tools are missing or do not work | Choose **Repair**. This also happens after removing the FFmpeg of the system. |
| YouTube did not answer at the last test | Look for a new version of yt-dlp, or try Nightly. The reason can also be the address of the server. Then [cookies](#cookies) can help: save them and choose **Test YouTube**. |
| … is installed, but YouTube did not work with it | The old version is still in use. Wait for the next one, or choose **Use … anyway**. |
| A test did not pass | The details name the tool or the reason. After an update, the version from before is still in use. |
| This is not a cookie file in Netscape format | Export the cookies again as `cookies.txt`, not as JSON. |
| There are no cookies of YouTube or SoundCloud in this file | Sign in to the site in the private window before exporting. |
| YouTube rejects them | The session has ended. Export new cookies, and close the window without signing out. |

`journalctl -u rustycast` or `docker logs rustycast` shows what the module did.

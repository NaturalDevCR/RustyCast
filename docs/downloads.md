# Download module

An optional module that prepares RustyCast to download music with [yt-dlp](https://github.com/yt-dlp/yt-dlp). **This version installs the tools, keeps them up to date when you ask for it, and stores cookies. It does not download music yet.** That comes in a later version.

The module is not included. Until an administrator installs it, RustyCast asks nobody for versions, and nothing of it runs in the background.

You are responsible for having the rights to the music that you download, and for following the terms of each service.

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
| Testing YouTube | about 415 MB |

With less, an installation that includes FFmpeg is refused before anything is downloaded. The test of YouTube is only left out, and the panel says so.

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

**Remove module** deletes the tools, the cookies and the settings of the module. Your music stays. Do this before you uninstall RustyCast if you keep the data folder, because `rustycast-update --uninstall` leaves everything in it.

## Cookies

Some videos need an account, and sometimes YouTube takes a server for a robot. For this, yt-dlp can use the cookies of an account. This version stores and tests them. It also uses those of YouTube when YouTube refuses the test of the tools without them, for example in an update or a repair.

> **Whoever has this file is signed in as the account.** YouTube can also block an account that is used this way, temporarily or forever. Use a secondary account, not your own.

1. Open a private window of the browser, sign in, and export the cookies as a file `cookies.txt` in Netscape format, for example with a browser extension that you trust.
2. Close the window without signing out. Signing out would end the session.
3. Choose the file under Administration > Modules, or paste its content, and choose **Save cookies**.

What happens to them:

- Only cookies of `youtube.com` and `soundcloud.com` are kept. All others in the file are dropped. The file can have up to 1 MB.
- They are in `modules/downloader/cookies.txt` in the data folder. They are not encrypted, but apart from root, only the user of the service can read the file (permissions `0600`).
- The panel never shows them again, only the site, whether there is a session, until when, and when you saved them. They do not appear in the log either.
- Only administrators can save, test and delete them. An API key with the role `admin` can too.

**Test cookies** asks YouTube for a list that only somebody who is signed in has, and says whether YouTube accepts them. There is no such test for SoundCloud. The test has not been tried with a real account yet.

**Delete cookies** removes them from the server, also when the module needs a repair. The session itself goes on until you end it in the settings of the account.

## Backups

The [backups](installation.md#backups) of RustyCast contain only the database. The tools and the cookies are not in them. A copy of the whole data folder or of the whole machine does contain the cookies, so keep it safe.

- After restoring a backup on another server, the module asks for **Repair**, and you have to save the cookies again.
- **Restoring a backup from before the installation removes the module.** At the next start, the server deletes its folder with the cookies. Install it again afterwards.
- Restoring an older backup on the same server can delete versions of the tools that this backup does not know. The module then asks for **Repair**, which downloads them again.

## Problems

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
| Some tools are missing or do not work | Choose **Repair**. This also happens after removing the FFmpeg of the system. |
| YouTube did not answer at the last test | Look for a new version of yt-dlp, or try Nightly. The reason can also be the address of the server. Then [cookies](#cookies) can help: save them and choose **Test YouTube**. |
| … is installed, but YouTube did not work with it | The old version is still in use. Wait for the next one, or choose **Use … anyway**. |
| A test did not pass | The details name the tool or the reason. After an update, the version from before is still in use. |
| This is not a cookie file in Netscape format | Export the cookies again as `cookies.txt`, not as JSON. |
| There are no cookies of YouTube or SoundCloud in this file | Sign in to the site in the private window before exporting. |
| YouTube rejects them | The session has ended. Export new cookies, and close the window without signing out. |

`journalctl -u rustycast` or `docker logs rustycast` shows what the module did.

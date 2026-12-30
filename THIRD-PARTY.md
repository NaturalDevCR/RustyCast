# Works of others in RustyCast

RustyCast itself is under the [MIT license](LICENSE). The executable also contains the works below.
[THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt) has the complete list with all license texts.

| Work | License | Use |
| --- | --- | --- |
| [LAME](https://lame.sourceforge.io) with its bindings `mp3lame-sys` and `mp3lame-encoder` | LGPL-2.0-or-later, bindings LGPL-3.0 | MP3 encoder |
| [Opus](https://opus-codec.org) | BSD-3-Clause | Opus encoder and decoder |
| [Symphonia](https://github.com/pdeljanov/Symphonia) | MPL-2.0 | Decoders and containers |
| [SQLite](https://sqlite.org) | Public domain | Database |
| [Svelte](https://svelte.dev), [Tailwind CSS](https://tailwindcss.com) | MIT | Interface |
| [Lucide](https://lucide.dev) | ISC | Icons |
| [Geist](https://github.com/vercel/geist-font) | OFL-1.1 | Typeface |

The audio analyzer also embeds [YAMNet](https://github.com/tensorflow/models/tree/master/research/audioset/yamnet) (Apache-2.0, The TensorFlow Authors). The J converted its weights, folded batch normalization and selected nine outputs. RustyCast adapts The J’s local inference and phrase analysis. See the [notice](crates/rustycast-media/assets/YAMNet-NOTICE.txt).

## LAME

LAME is linked statically. You have the right to use another version of it: replace the source of
`mp3lame-sys` with a [`[patch]` section](https://doc.rust-lang.org/cargo/reference/overriding-dependencies.html)
in `Cargo.toml` and build RustyCast again as described in
[Development](docs/development.md). The source code of all libraries is on
[crates.io](https://crates.io) in the versions named in `Cargo.lock`.

## FFmpeg

FFmpeg is not part of RustyCast. If it is installed, RustyCast runs it as a separate program for
rare formats. The images `latest-ffmpeg` contain the package from Debian, under the GPL.

## Download module

The tools of the optional [download module](docs/downloads.md) are not part of RustyCast. The server
downloads them from the projects below when an administrator asks for it, and runs them as separate
programs.

| Tool | License |
| --- | --- |
| [yt-dlp](https://github.com/yt-dlp/yt-dlp) | Unlicense. Its builds contain components under other licenses |
| [QuickJS-ng](https://github.com/quickjs-ng/quickjs) | MIT |
| [FFmpeg](https://ffmpeg.org), in the [builds of the yt-dlp project](https://github.com/yt-dlp/FFmpeg-Builds) | GPL |

## Country database

The database for access rules by country is downloaded only when you ask for it. It is
[DB-IP Lite](https://db-ip.com), under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).

## Deep analysis

The optional [Deep Analysis runtime](docs/deep-packaging.md) is distributed separately. Its
archive includes license notices, build scripts and the sources for its FFmpeg and libsndfile
builds. RustyCast downloads the two model checkpoints from their publishers during setup.
The runtime uses madmom's source code and omits its separate models and data submodule.

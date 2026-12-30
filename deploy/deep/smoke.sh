#!/bin/sh
set -eu
worker=$(cat /src/crates/rustycast-server/src/library/deep.py)
test "$(id -u)" != 0
mkdir "$STAGE"
cd "$STAGE"

if [ "$STAGE" = prepare ]; then
    root="/data/work/initial path"
    mkdir "$root"
    tar xzf "/dist/rustycast-deep-linux-$(uname -m).tar.gz" -C "$root"
    test ! -e "$root/models"
    test -z "$(find "$root" ! -type f ! -type d -print -quit)"
    du -sh "$root"
else
    root="/data/work/another path/runtime"
    mkdir "/data/work/another path"
    mv "/data/work/initial path" "$root"
fi
export PATH="$root/bin:/usr/bin:/bin"
python -I -c 'import sys, torch
assert sys.prefix == sys.argv[1] and sys.version_info[:2] == (3, 11)
assert torch.version.cuda is None' "$root"

# Match the Rust worker's isolated invocation, including a fresh HOME per job.
env -i PATH="$PATH" HOME="$PWD" TMPDIR="$PWD" RUSTYCAST_DEEP_MANAGED=1 RUSTYCAST_DEEP_THREADS=2 \
    /dist/no-jit "$root/bin/python" -I -c "$worker" "--$STAGE" >result.json
# Host migration only accepts regular files and directories, including the model cache.
test -z "$(find "$root" ! -type f ! -type d -print -quit)"
if [ "$STAGE" = test ]; then
    python -I -c 'import json
result = json.load(open("result.json"))
assert all(isinstance(result[key], list) for key in ("sections", "vocals", "bars"))'
    for stem in bass drums other vocals; do test -s "demix/htdemucs/track/$stem.wav"; done
    # A torchaudio fallback could otherwise mask a broken FFmpeg build.
    ffprobe -v error -show_streams probe.wav >/dev/null
    ffmpeg -v error -y -i probe.wav -f f32le -ar 44100 decoded.pcm
    test -s decoded.pcm
    cat result.json
fi

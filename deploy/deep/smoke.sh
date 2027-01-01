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
    if [ "$STAGE" = test ]; then
        mkdir "/data/work/another path"
        mv "/data/work/initial path" "$root"
    fi
fi
export PATH="$root/bin:/usr/bin:/bin"
python -I -c 'import sys, torch, demucs, safetensors
assert demucs.__version__ == "4.1.0" and safetensors.__version__ == "0.8.0"
assert sys.prefix == sys.argv[1] and sys.version_info[:2] == (3, 11)
assert torch.version.cuda is None' "$root"

if [ "$STAGE" = small ]; then
    # Install the optional separator and analyze with it, under the same restrictions.
    for mode in --install-small --test; do
        env -i PATH="$PATH" HOME="$PWD" TMPDIR="$PWD" RUSTYCAST_DEEP_MANAGED=1 RUSTYCAST_DEEP_THREADS=4 \
            RUSTYCAST_SEPARATOR=small RUSTYCAST_FISSION_DIR="$PWD/small" \
            /dist/no-jit "$root/bin/python" -I -c "$worker" "$mode" >result.json
    done
    for stem in bass drums other vocals; do test -s "demix/htdemucs/track/$stem.wav"; done
    python -I -c 'import json
result = json.load(open("result.json"))
assert result["benchmark"]["seconds"] > 0 and result["benchmark"]["device"] == "cpu"'
    cat result.json
    exit
fi

# Match the Rust worker's isolated invocation, including a fresh HOME per process.
env -i PATH="$PATH" HOME="$PWD" TMPDIR="$PWD" RUSTYCAST_DEEP_MANAGED=1 RUSTYCAST_DEEP_THREADS=2 \
    /dist/no-jit "$root/bin/python" -I -c "$worker" "--$STAGE" >result.json
# Host migration only accepts regular files and directories, including the model cache.
test -z "$(find "$root" ! -type f ! -type d -print -quit)"
if [ "$STAGE" = test ]; then
    mkdir one two
    printf '["%s/probe.wav","%s/one"]\n["%s/probe.wav","%s/two"]\n' "$PWD" "$PWD" "$PWD" "$PWD" |
        env -i PATH="$PATH" HOME="$PWD" TMPDIR="$PWD" RUSTYCAST_DEEP_MANAGED=1 RUSTYCAST_DEEP_THREADS=2 \
        /dist/no-jit "$root/bin/python" -I -c "$worker" --serve
    python -I -c 'import json
result = json.load(open("result.json"))
assert result["benchmark"]["seconds"] > 0 and result["benchmark"]["device"] == "cpu"
for name, warm in [("one", False), ("two", True)]:
    job = json.load(open(name+"/result.json"))
    assert job["benchmark"]["warm"] is warm
    assert json.load(open(name+"/progress.json"))["percent"] == 99
    for key in ("sections", "vocals", "bars"):
        assert isinstance(result[key], list) and result[key] == job[key]'
    for stem in bass drums other vocals; do test -s "demix/htdemucs/track/$stem.wav"; done
    # Exercise both FFmpeg tools directly as well.
    ffprobe -v error -show_streams probe.wav >/dev/null
    ffmpeg -v error -y -i probe.wav -f f32le -ar 44100 decoded.pcm
    test -s decoded.pcm
    cat result.json
fi

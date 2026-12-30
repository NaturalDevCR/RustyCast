#!/bin/sh
set -eu
arch=$(uname -m)
root=$PWD/runtime
py=$root/lib/python3.11
site=$py/site-packages
mkdir -p "$root/bin" "$root/lib" "$root/sources"
install -s python/install/bin/python3.11 "$root/bin/python"
install ffmpeg-9.0.3/ffmpeg ffmpeg-9.0.3/ffprobe "$root/bin/"
cp -a python/install/lib/python3.11 "$root/lib/"
cp -a python/licenses "$root/"
cp antlr-license ffmpeg-9.0.3/COPYING.LGPLv2.1 libsndfile-1.2.2/COPYING "$root/licenses/"
cp ffmpeg.tar.xz libsndfile.tar.xz /src/deploy/deep/*.sh /src/deploy/deep/requirements.txt \
    /src/deploy/deep/inference.py /src/docs/deep-packaging.md "$root/sources/"

# Use a replaceable libsndfile for local WAV stems. FFmpeg handles input codecs.
cpu=$arch
if [ "$cpu" = aarch64 ]; then cpu=arm64; fi
mkdir "$site/_soundfile_data"
touch "$site/_soundfile_data/__init__.py"
install -s libsndfile-1.2.2/src/.libs/libsndfile.so "$site/_soundfile_data/libsndfile_$cpu.so"
(cd "$site" && "$root/bin/python" -I /src/deploy/deep/inference.py)
patchelf --set-rpath "\$ORIGIN/../torch/lib" "$site"/natten/libnatten*.so

# Torchaudio expects system OpenMP even though CPU Torch ships a private copy.
# Reuse the same implementation on slim images without libgomp installed.
audio="$site/torchaudio/lib/libtorchaudio.so"
if patchelf --print-needed "$audio" | grep -qx libgomp.so.1; then
    for omp in "$site"/torch.libs/libgomp*.so* "$site"/torch/lib/libgomp*.so*; do
        if [ -f "$omp" ]; then break; fi
    done
    test -f "$omp"
    cp "$omp" "$(dirname "$audio")/libgomp.so.1"
    patchelf --add-rpath "\$ORIGIN" "$audio"
fi

# Drop build products, Python tools and unused GUI, test and DB bindings.
rm -rf "$py"/config-3.11-* "$py/test" "$py/ensurepip" "$py/idlelib" "$py/tkinter" \
    "$py"/lib-dynload/_tkinter.* "$py"/lib-dynload/_dbm.* \
    "$site"/pip "$site"/pip-*.dist-info "$site"/Cython* "$site"/cython.py "$site"/pyximport \
    "$site"/wheel* "$site"/pytest_runner* "$site"/ptr.py "$site"/torch/include \
    "$site"/CMake* "$site"/cmake_install.cmake "$site"/Makefile
find "$root" -type d -name __pycache__ -prune -exec rm -rf {} +
test ! -s "$site/madmom/models/__init__.py"
test -z "$(find "$site/madmom/models" -mindepth 1 ! -name __init__.py -print -quit)"
test -z "$(find "$root" ! -type f ! -type d -print -quit)"
cd "$root"
tar --sort=name --hard-dereference --owner=0 --group=0 --mode='u+rwX,go+rX,go-w' \
    -czf "/dist/rustycast-deep-linux-$arch.tar.gz" bin lib licenses sources

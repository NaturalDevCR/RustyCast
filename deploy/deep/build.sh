#!/bin/sh
# Runs in a disposable Debian 12 builder. Only /dist is writable on the host.
set -eu
arch=$(uname -m)
case "$arch" in
    x86_64) sha=25e87569fd4a74b30dbc011ff07bd010a08eb855a91c32a971815d5d5c376312 ;;
    aarch64) sha=7047c725b9cfdef2d18152255d2fc2a6c5511390d26429f618b1c38ac920ae92 ;;
    *) exit 1 ;;
esac
apt-get update -qq
apt-get install -y -qq --no-install-recommends build-essential ca-certificates curl cmake \
    nasm ninja-build patchelf pkg-config xz-utils zstd >/dev/null

mkdir /build
cd /build
fetch() {
    curl -fsSL --retry 3 --proto '=https' "$2" -o "$1"
    echo "$3  $1" | sha256sum -c -
}

# The full python-build-standalone archive contains headers and license texts.
fetch python.tar.zst \
    "https://github.com/astral-sh/python-build-standalone/releases/download/20261215/cpython-3.11.18%2B20261215-$arch-unknown-linux-gnu-pgo%2Blto-full.tar.zst" "$sha"
tar xf python.tar.zst python/install python/licenses
fetch madmom.tar.gz \
    https://codeload.github.com/CPJKU/madmom/tar.gz/27f032e8947204902c675e5e341a3faf5dc86dae \
    9ed8d684642891cb51b78231ee6226143f5d45aee5dcfc3ba7cfeb7c97ab8900
mkdir madmom
tar xf madmom.tar.gz -C madmom --strip-components=1
fetch natten-0.17.1.tar.gz \
    https://files.pythonhosted.org/packages/06/64/c5a2773705d2cd09284d03368ac4a8fc85fb9da02514fc3aefa43692a775/natten-0.17.1.tar.gz \
    a2142722faa41fa3ae6d22e91ed527b2a6da5c4fe09a006f36d68edccaf9c643
fetch antlr-license https://raw.githubusercontent.com/antlr/antlr4/4.9.3/LICENSE.txt \
    b1b379fcaf3219593a4c433feb1b35c780bed23fafaae440b1ae2771a9521e3a
sh /src/deploy/deep/python.sh

fetch ffmpeg.tar.xz https://ffmpeg.org/releases/ffmpeg-9.0.3.tar.xz \
    ca9648b3add91f598ae8fecdddc18d8e58adc210efff22fd14a3ed39664aa7da
tar xf ffmpeg.tar.xz
(cd ffmpeg-9.0.3 && sh /src/deploy/deep/ffmpeg.sh)
fetch libsndfile.tar.xz https://github.com/libsndfile/libsndfile/releases/download/1.2.2/libsndfile-1.2.2.tar.xz \
    3799ca9924d3125038880367bf1468e53a1b7e3686a934f098b7e1d286cdb80e
tar xf libsndfile.tar.xz
# libsndfile's configure and make steps also use the bundled Python.
export PATH="$PWD/python/install/bin:$PATH"
(cd libsndfile-1.2.2 && ./configure --disable-static --disable-external-libs --disable-mpeg --disable-full-suite && make -j4)
gcc -O2 -Wall /src/deploy/deep/no-jit.c -o /dist/no-jit
sh /src/deploy/deep/archive.sh

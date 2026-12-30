#!/bin/sh
# Run inside the unmodified FFmpeg source tree. Demucs invokes these tools
# separately to probe local tracks and decode them to raw floating point PCM.
set -eu
./configure --disable-autodetect --disable-doc --disable-debug --disable-network \
    --disable-ffplay --disable-avdevice --disable-swscale --disable-everything \
    --enable-protocol=file,pipe \
    --enable-demuxer=aac,aiff,ape,asf,caf,flac,matroska,mov,mp3,mpc,mpc8,ogg,wav,wv \
    --enable-parser=aac,flac,mpegaudio,opus,vorbis \
    --enable-decoder=aac,alac,ape,flac,mp2,mp3,mp3float,mpc7,mpc8,opus,vorbis,wavpack,wmav1,wmav2,wmapro,wmalossless \
    --enable-decoder=pcm_s8,pcm_u8,pcm_s16le,pcm_s16be,pcm_s24le,pcm_s24be,pcm_s32le,pcm_s32be,pcm_f32le,pcm_f32be,pcm_f64le,pcm_f64be \
    --enable-filter=aresample,aformat,anull,atrim,pan \
    --enable-encoder=pcm_f32le,pcm_s16le --enable-muxer=wav,pcm_f32le,pcm_s16le
make -j4 ffmpeg ffprobe

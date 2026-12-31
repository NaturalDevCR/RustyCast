# Publishing the Deep Analysis runtime

The optional runtime has its own release cycle. Publish **deep-v2** before publishing the server release that targets it. Keep deep-v1 available for previous servers. The installer looks up this tag and checks the GitHub release asset's SHA-256 digest before extracting it. The normal server release workflow and Docker images do not include Python or weights.

## Build and test

Run **Deep Analysis runtime** manually in GitHub Actions to test both architectures without publishing. Each job runs natively on its target CPU and builds inside Debian 12. To reproduce one job from the repository root on a Linux Docker engine, run

```sh
mkdir -p dist
docker run --rm -v "$PWD:/src:ro" -v "$PWD/dist:/dist" debian:bookworm sh /src/deploy/deep/build.sh
sh deploy/deep/test.sh dist
```

Use a fresh output directory. Only the builder installs packages. The tests use UID 1000 in Debian 12 slim without system Python or FFmpeg. They extract the archive, run the server's embedded worker with `--prepare`, move the entire installation to a different path with spaces, then run `--test` in a new container with networking disabled. A seccomp filter exercises the executable memory restrictions of `rustycast.service`. The test checks the CPU build, four separated stems, the inference result and both audio tools. Two consecutive jobs through the same offline worker verify progress reporting, model reuse and agreement with the benchmark result. The temporary Docker volume, including downloaded weights, is deleted on exit.

## Release

After both jobs pass and the changes are reviewed, push the `deep-v2` tag at that revision. The tag triggers a fresh build. Publication requires both architectures to pass. The workflow creates a separate prerelease with provenance attestations, `SHA256SUMS` and the following files.

- `rustycast-deep-linux-x86_64.tar.gz`
- `rustycast-deep-linux-aarch64.tar.gz`

Check both assets and their GitHub digests before publishing the dependent server release. Leave the tag and assets immutable. For a replacement, bump the workflow tag, release title and server installer tag together. Keep the previous release available for older servers.

The archives contain only relative directories and regular files. The entry points are `bin/python`, `bin/ffmpeg` and `bin/ffprobe`. The server puts this directory first in PATH. The model cache is relative to the interpreter prefix. The worker needs an executable filesystem and a writable temporary directory. The CI test launcher `no-jit` stays outside the archive.

## Dependencies and redistribution

Review source changes, release checksums, license files and both smoke tests on every dependency update. The build pins downloadable archives in `build.sh` and the Python distributions in `requirements.txt`. Those pins target CPython 3.11 on Linux with glibc. The x86_64 PyTorch wheels come from the CPU index and the aarch64 wheels from PyPI. Use only the files matching those platforms when refreshing hashes.

- [Python Build Standalone](https://github.com/astral-sh/python-build-standalone/releases/tag/20261215) supplies CPython and native dependencies. The archive retains its notices under `licenses/`. Python distribution notices are in `lib/python3.11/site-packages/*.dist-info/`. The build adds the missing ANTLR runtime notice under `licenses/`.
- [Demucs](https://github.com/adefossez/demucs), [All-In-One](https://github.com/mir-aidj/all-in-one) and [NATTEN](https://github.com/SHI-Labs/NATTEN) are MIT licensed. [PyTorch](https://github.com/pytorch/pytorch) includes BSD and third-party notices. NATTEN is built against the packaged CPU Torch libraries and finds them through a relative ELF search path. When torchaudio requires libgomp, the runtime supplies the OpenMP library bundled by Torch alongside torchaudio.
- The [madmom license](https://github.com/CPJKU/madmom/blob/27f032e8947204902c675e5e341a3faf5dc86dae/LICENSE) separates BSD source from CC BY-NC-SA data and models. The build omits the models submodule and provides an empty Python package for the import. All-In-One uses the signal processors and a beat tracker driven by its own predictions. The archive check rejects any payload in that empty package.
- `inference.py` defers MP3 encoding, plotting and sonification imports and computes frame times directly from the hop size and sample rate. This avoids loading LLVM, which probes executable memory even when JIT compilation is disabled. This runtime uses Demucs 4.1.0 with [Safetensors](https://github.com/huggingface/safetensors) and the bundled FFmpeg reader. It omits the optional CLI path through sphn. This runtime is for inference only.
- [FFmpeg](https://ffmpeg.org/legal.html) and [libsndfile](https://github.com/libsndfile/libsndfile) use LGPL builds without external codecs. Their license texts are in `licenses/`. The archive includes both unmodified source tarballs, configuration and build scripts under `sources/`. To rebuild FFmpeg, unpack `ffmpeg.tar.xz` and run `sh /path/to/sources/ffmpeg.sh` inside the extracted tree. Replace both executables under `bin/`. For libsndfile, unpack `libsndfile.tar.xz`, run the configure and make commands from `build.sh` and replace the shared library under `site-packages/_soundfile_data/`.

Neither model checkpoint is distributed in the runtime. Installation retrieves the [HTDemucs safetensors](https://huggingface.co/adefossez/HTDemucs) and [All-In-One](https://huggingface.co/taejunkim/allinone) checkpoints from their publishers and checks their hashes in `deep.py`. Review the terms for the model files separately from the software licenses.

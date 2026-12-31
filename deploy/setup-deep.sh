#!/bin/sh
# Optional models. Set RUSTYCAST_DEEP_CUDA=1 for CUDA on Linux x86-64. Run as the owner of a new environment, outside the service.
set -eu
venv=${1:?Give an absolute path to a new Python environment}
case "$venv" in
    /*) ;;
    *) echo 'Use an absolute path.' >&2; exit 1 ;;
esac
if [ -e "$venv" ] || [ -L "$venv" ]; then
    echo 'The destination already exists. Choose a new directory.' >&2
    exit 1
fi
root=$(CDPATH='' cd -- "$(dirname "$0")/.." && pwd)
worker="$root/crates/rustycast-server/src/library/deep.py"
test -r "$worker"
for tool in uv git ffmpeg c++; do
    command -v "$tool" >/dev/null || { echo "Missing $tool" >&2; exit 1; }
done

platform="$(uname -s)-$(uname -m)"
case "${RUSTYCAST_DEEP_CUDA:-0}" in
    0) index=cpu ;;
    1)
        [ "$platform" = Linux-x86_64 ] || { echo 'CUDA setup needs Linux x86-64.' >&2; exit 1; }
        index=cu124 ;;
    *) echo 'RUSTYCAST_DEEP_CUDA must be 0 or 1.' >&2; exit 1 ;;
esac
uv venv --python 3.11 "$venv"
python="$venv/bin/python"
export PATH="$venv/bin:$PATH"
install_packages() {
    uv pip install --python "$python" "$@"
}
install_packages numpy==1.26.4 cython==0.29.37 setuptools==69.5.1 wheel ninja 'cmake<4'
if [ "$platform" = Linux-x86_64 ]; then
    install_packages --index-url "https://download.pytorch.org/whl/$index" torch==2.5.1 torchaudio==2.5.1
fi
install_packages torch==2.5.1 torchaudio==2.5.1 numpy==1.26.4 demucs==4.1.0 safetensors==0.8.0 \
    huggingface-hub==0.36.2 hydra-core librosa==0.10.2.post1 matplotlib scipy==1.13.1 setuptools==69.5.1
install_packages --no-build-isolation 'madmom @ git+https://github.com/CPJKU/madmom.git@27f032e8947204902c675e5e341a3faf5dc86dae'
export NATTEN_N_WORKERS="${NATTEN_N_WORKERS:-1}"
install_packages --no-build-isolation natten==0.17.1
install_packages --no-deps allin1==1.1.0
if [ "$index" = cu124 ]; then
    "$python" -I -c 'import torch
if not torch.version.cuda:
    raise SystemExit("Missing CUDA support in PyTorch")
if not torch.cuda.is_available():
    print("No visible CUDA device. Check GPU access before enabling acceleration.")'
fi
unset HF_HOME TORCH_HOME HF_HUB_CACHE HUGGINGFACE_HUB_CACHE
"$python" -I "$worker" --prepare
printf 'RUSTYCAST_DEEP_PYTHON=%s\n' "$python"

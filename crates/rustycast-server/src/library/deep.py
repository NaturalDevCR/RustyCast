"""Embedded CPU worker for one recording. Only --prepare may fetch model weights."""
import contextlib
import hashlib
import json
import os
from pathlib import Path
import sys

PREPARE = sys.argv[1:] == ["--prepare"]
TEST = sys.argv[1:] == ["--test"]
MANAGED = os.environ.get("RUSTYCAST_DEEP_MANAGED") == "1"
THREADS = max(1, min(16, int(os.environ.get("RUSTYCAST_DEEP_THREADS", "2"))))
if MANAGED:
    import certifi
    os.environ["SSL_CERT_FILE"] = certifi.where()
    os.environ["NUMBA_DISABLE_JIT"] = "1"
    os.environ["HF_HUB_DISABLE_XET"] = "1"
models = Path(sys.prefix) / "models"
os.environ.setdefault("TORCH_HOME", str(models / "torch"))
os.environ.setdefault("HF_HOME", str(models / "hf"))
if not PREPARE:
    os.environ["MPLCONFIGDIR"] = str(Path.cwd() / "mpl")
    os.environ["NUMBA_CACHE_DIR"] = str(Path.cwd() / "numba")
    os.environ["HF_HUB_OFFLINE"] = "1"
os.environ["HF_HUB_DISABLE_TELEMETRY"] = "1"
os.environ["OMP_NUM_THREADS"] = str(THREADS)
os.environ["MKL_NUM_THREADS"] = str(THREADS)
os.environ["OPENBLAS_NUM_THREADS"] = "1"

import numpy as np
import soundfile as sf
import torch
from demucs.apply import apply_model
from demucs.pretrained import get_model
from demucs.separate import load_track
from huggingface_hub import hf_hub_download
import allin1


def weights():
    url = "https://dl.fbaipublicfiles.com/demucs/hybrid_transformer/955717e8-8726e21a.th"
    checkpoint = Path(torch.hub.get_dir()) / "checkpoints" / url.split("/")[-1]
    if PREPARE and not checkpoint.exists():
        checkpoint.parent.mkdir(parents=True, exist_ok=True)
        torch.hub.download_url_to_file(url, str(checkpoint), hash_prefix="8726e21a")
    structure = hf_hub_download("taejunkim/allinone", "harmonix-fold0-0vra4ys2.pth",
                                local_files_only=not PREPARE)
    # Keep the managed directory portable across backups and host migrations.
    if MANAGED and PREPARE and Path(structure).is_symlink():
        Path(structure).resolve(strict=True).replace(structure)
    for path, digest in (
        (checkpoint, "8726e21a993978c7ba086d3872e7608d7d5bfca646ca4aca459ffda844faa8b4"),
        (structure, "0db596dfb0995f41d62f6267d76a9d54c046f1649bd35e1dbeca0c5f9a7b8acd"),
    ):
        with open(path, "rb") as f:
            if hashlib.file_digest(f, "sha256").hexdigest() != digest:
                raise ValueError("Unexpected model version")


def intervals(vocal, mix, rate):
    # Require both an absolute floor relative to the singer and a local share
    # of the mix. Join breath-sized gaps and discard isolated leakage.
    width = rate // 20
    def power(x):
        return np.mean(x[:, :x.shape[1] // width * width].reshape(2, -1, width)**2, axis=(0, 2))
    v = power(vocal)
    threshold = max(1e-8, np.percentile(v, 95) * 0.008)
    active = np.flatnonzero((v > threshold) & (v > 0.035 * power(mix)))
    result = []
    for part in np.split(active, np.flatnonzero(np.diff(active) > 7) + 1):
        if len(part) >= 8:
            result.append([int(part[0]) / 20, (int(part[-1]) + 1) / 20])
    return result


@torch.no_grad()
def analyze(path, root):
    torch.set_num_threads(THREADS)
    if MANAGED:
        torch.backends.mkldnn.enabled = False
    model = get_model("htdemucs").cpu().eval()
    rate = model.samplerate
    wave = load_track(path, 2, rate)
    if not 29 <= wave.shape[1] / rate <= 601:
        raise ValueError("Unexpected duration")
    ref = wave.mean(0)
    std = ref.std().clamp_min(1e-7)
    sources = apply_model(model, ((wave - ref.mean()) / std)[None], device="cpu",
                          shifts=0, split=True, num_workers=0)[0] * std + ref.mean()
    stems = root / "demix" / "htdemucs" / "track"
    stems.mkdir(parents=True)
    for name, stem in zip(model.sources, sources):
        sf.write(stems / (name + ".wav"), stem.numpy().T, rate)
    voice = intervals(sources[model.sources.index("vocals")].numpy(), wave.numpy(), rate)
    del sources, model
    # All-In-One reuses the four local stems under this stable basename.
    alias = root / "track.wav"
    sf.write(alias, wave.numpy().T, rate)
    del wave
    result = allin1.analyze(alias, model="harmonix-fold0", device="cpu", multiprocess=False,
                            demix_dir=root / "demix", spec_dir=root / "spec", keep_byproducts=True)
    labels = {"intro": "intro", "verse": "verse", "chorus": "chorus", "bridge": "bridge",
              "outro": "outro", "break": "break", "solo": "instrumental", "inst": "instrumental"}
    sections = [{"time": float(s.start), "kind": labels[s.label]} for s in result.segments if s.label in labels]
    return dict(sections=sections, vocals=voice, bars=list(map(float, result.downbeats)))


if __name__ == "__main__":
    with contextlib.redirect_stdout(sys.stderr):
        weights()
        if PREPARE:
            raise SystemExit(0)
        if TEST:
            # Exercise decoding and both models offline without reading the music library.
            probe = Path.cwd() / "probe.wav"
            t = np.arange(31 * 44100) / 44100
            sf.write(probe, np.sin(t * 2 * np.pi * 220) * (0.25 + 0.2 * np.cos(4 * np.pi * t)), 44100)
            data = analyze(probe, Path.cwd())
        else:
            data = analyze(Path(sys.argv[1]).resolve(strict=True), Path(sys.argv[2]))
    print(json.dumps(data, allow_nan=False))

"""Embedded analysis worker. Only --prepare may fetch model weights."""
import contextlib
from functools import cache
import time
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
from allin1.models import load_pretrained_model
from allin1.helpers import run_inference
from allin1.spectrogram import extract_spectrograms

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


def publish(path, data):
    scratch = path.with_suffix(".tmp")
    scratch.write_text(json.dumps(data, allow_nan=False), encoding="utf-8")
    scratch.replace(path)


@cache
def networks():
    torch.set_num_threads(THREADS)
    if MANAGED:
        torch.backends.mkldnn.enabled = False
    return (get_model("htdemucs").cpu().eval(),
            load_pretrained_model(model_name="harmonix-fold0", device="cpu"))


class Segments:
    """Demucs submits all splits, then consumes the futures in order. Stay single-threaded
    here: Torch already has its share of the server's thread budget."""
    def __init__(self, advance):
        self.advance = advance
        self.total = self.done = 0

    def submit(self, fn, *args, **kwargs):
        self.total += 1
        def compute():
            value = fn(*args, **kwargs)
            self.done += 1
            self.advance(self.done, self.total)
            return value
        return Deferred(compute)


class Deferred:
    def __init__(self, compute):
        self.result = compute


@torch.no_grad()
def analyze(path, root):
    start = time.monotonic()
    warm = networks.cache_info().currsize != 0
    model, structure = networks()
    # The bundled NATTEN extension is CPU-only. Accelerate separation independently.
    device = "cpu"
    if os.getenv("RUSTYCAST_DEEP_DEVICE") == "auto" and torch.cuda.is_available():
        device = "cuda"

    def report(phase, percent):
        publish(root / "progress.json", dict(phase=phase, percent=percent, device=device))

    report("decoding", 2)
    rate = model.samplerate
    wave = load_track(path, 2, rate)
    if not 29 <= wave.shape[1] / rate <= 601:
        raise ValueError("Unexpected duration")
    ref = wave.mean(0)
    std = ref.std().clamp_min(1e-7)
    separation = time.monotonic()

    def separate():
        report("separating", 5)
        pool = Segments(lambda n, total: report("separating", 5 + 60 * n // total))
        return apply_model(model, ((wave - ref.mean()) / std)[None], device=device,
                           shifts=0, split=True, pool=pool)[0] * std + ref.mean()

    sources = None
    try:
        sources = separate()
    except RuntimeError:
        if device != "cuda":
            raise
        # Retry the same recording on the CPU if a GPU operation fails or runs out of VRAM.
        device = "cpu"
        os.environ["RUSTYCAST_DEEP_DEVICE"] = "cpu"
        model.cpu()
    if sources is None:
        torch.cuda.empty_cache()
        sources = separate()
    features = time.monotonic()
    report("spectrogram", 66)
    stems = root / "demix" / "htdemucs" / "track"
    stems.mkdir(parents=True)
    for name, stem in zip(model.sources, sources):
        sf.write(stems / (name + ".wav"), stem.numpy().T, rate)
    voice = intervals(sources[model.sources.index("vocals")].numpy(), wave.numpy(), rate)
    del sources, stem, wave, ref
    # Use the same inference path as allin1.analyze without reloading the network,
    # rechecking separated files or writing an additional copy of the full recording.
    spec, = extract_spectrograms([stems], root / "spec", multiprocess=False)
    report("structure", 72)
    result = run_inference(path=path, spec_path=spec, model=structure, device="cpu",
                           include_activations=False, include_embeddings=False)
    labels = {"intro": "intro", "verse": "verse", "chorus": "chorus", "bridge": "bridge",
              "outro": "outro", "break": "break", "solo": "instrumental", "inst": "instrumental"}
    sections = [{"time": float(s.start), "kind": labels[s.label]} for s in result.segments if s.label in labels]
    report("saving", 99)
    end = time.monotonic()
    benchmark = dict(seconds=end-start, separation=features-separation, structure=end-features,
                     threads=THREADS, device=device, warm=warm)
    return dict(sections=sections, vocals=voice, bars=list(map(float, result.downbeats)), benchmark=benchmark)


if __name__ == "__main__":
    with contextlib.redirect_stdout(sys.stderr):
        weights()
        if PREPARE:
            raise SystemExit(0)
        if sys.argv[1:] == ["--serve"]:
            for line in sys.stdin.buffer:
                path, folder = map(Path, json.loads(line))
                publish(folder / "result.json", analyze(path, folder))
            raise SystemExit(0)
        if TEST:
            probe = Path.cwd() / "probe.wav"
            t = np.arange(31 * 44100) / 44100
            sf.write(probe, np.sin(t * 2 * np.pi * 220) * (0.25 + 0.2 * np.cos(4 * np.pi * t)), 44100)
            data = analyze(probe, Path.cwd())
        else:
            data = analyze(Path(sys.argv[1]).resolve(strict=True), Path(sys.argv[2]))
    print(json.dumps(data, allow_nan=False))

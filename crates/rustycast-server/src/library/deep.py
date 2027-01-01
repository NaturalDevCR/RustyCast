"""Embedded analysis worker. Only explicit setup actions fetch model files."""
import contextlib
from functools import cache, partial
import time
import hashlib
import json
import os
from pathlib import Path
import sys

PREPARE = sys.argv[1:] == ["--prepare"]
INSTALL_SMALL = sys.argv[1:] == ["--install-small"]
SMALL = os.getenv("RUSTYCAST_SEPARATOR") == "small"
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
import demucs
from demucs.apply import apply_model, BagOfModels
from demucs.audio import AudioFile
from huggingface_hub import hf_hub_download
from allin1.models import load_pretrained_model
from allin1.helpers import run_inference
from allin1.spectrogram import extract_spectrograms

torch.set_num_threads(THREADS)
if MANAGED:
    # oneDNN generates machine code, which rustycast.service forbids for every process
    # (MemoryDenyWriteExecute). This has to hold for all modes, including installation.
    torch.backends.mkldnn.enabled = False


# Existing deep-v1 slots and manually installed 4.0.1 environments keep using
# their verified Torch checkpoint until the administrator updates the runtime.
LEGACY = demucs.__version__ == "4.0.1"


def hub_file(repo, filename, revision=None):
    path = Path(hf_hub_download(repo, filename, revision=revision, local_files_only=not PREPARE))
    # Keep the managed directory portable across backups and host migrations.
    if MANAGED and PREPARE and path.is_symlink():
        path.resolve(strict=True).replace(path)
    return path


@cache
def weights():
    if LEGACY:
        url = "https://dl.fbaipublicfiles.com/demucs/hybrid_transformer/955717e8-8726e21a.th"
        checkpoint = Path(torch.hub.get_dir()) / "checkpoints" / url.split("/")[-1]
        if PREPARE and not checkpoint.exists():
            checkpoint.parent.mkdir(parents=True, exist_ok=True)
            torch.hub.download_url_to_file(url, str(checkpoint), hash_prefix="8726e21a")
        digest = "8726e21a993978c7ba086d3872e7608d7d5bfca646ca4aca459ffda844faa8b4"
    else:
        checkpoint = hub_file("adefossez/HTDemucs", "955717e8.safetensors",
                              "cbc8a9b1a87023b7fd74e7b3412e6321c0eab003")
        digest = "d9fa14133cfcc034a6758923bb3a8ca9f8dfd0b582134643bbf83f72c17576dd"
    structure = hub_file("taejunkim/allinone", "harmonix-fold0-0vra4ys2.pth")
    for path, expected in (
        (checkpoint, digest),
        (structure, "0db596dfb0995f41d62f6267d76a9d54c046f1649bd35e1dbeca0c5f9a7b8acd"),
    ):
        with open(path, "rb") as f:
            if hashlib.file_digest(f, "sha256").hexdigest() != expected:
                raise ValueError(f"Unexpected model version: {path.name}")
    return checkpoint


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


# Pinned inference files for the CPU runtime.
FISSION_FILES = {
    "stem_fission/__init__.py": "cd416cd3dd4f046e6616263407039b139479e17e9f7bb6af80351a0e5676a4f0",
    "stem_fission/audio.py": "aba30f36379e131be09ada2b5dae9d85885c19df6e0f0b300d49a348a5391570",
    "stem_fission/encoder.py": "9dbe421fa4adadbb5c1b7cd230f6c32e6c2af261f9680dc56a96a5ad257e76d7",
    "stem_fission/models.py": "a24b31002c5857f79eb8e47c5994fdd7cebeadf1903cf8ac1769062755edae1f",
    "stem_fission/pipeline.py": "2eedfe38cd29da87448e970d40180fa9e5ef46a22374b098722d244ef87353b7",
    "stem_fission/rotary.py": "62655ae8da4182f32fe0d2afa0948fa0a39cc2b1758cd8713e8d4d1b0672c629",
    "stem_fission/separator.py": "4f894dd25bfeb61a6c8ce7125ae02e6bc62507a344d07dead671b611737158c9",
    "LICENSE": "da6d3703ed11cbe42bd212c725957c98da23cbff1998c05fa4b3d976d1a58e93",
    "LICENSE_PupuM2D": "70572f35d4aefaf0132cbb0e3a697cfa54498a955a0b1583657e61b034ba3c0d",
    "stem-fission-v1-Small-encoder-da2aaa09.pt": "da2aaa09c546e89a4cb7329797e0dc8c7430befb42652e62fe184f6b71b3ceee",
    "stem-fission-v1-Small-separator-967e9642.pt": "967e9642af28005e741453542be00846cccb0dbd58bff67c0164514f60ebcef3",
}


def small_files():
    import urllib.request
    directory = Path(os.environ["RUSTYCAST_FISSION_DIR"])
    for name, expected in FISSION_FILES.items():
        path = directory / name
        if INSTALL_SMALL:
            path.parent.mkdir(parents=True, exist_ok=True)
            base = ("https://huggingface.co/facebook/stem-fission/resolve/42d524af9997186360cc6a5dcc227c6100ac178a/"
                    if name.endswith(".pt") else
                    "https://raw.githubusercontent.com/facebookresearch/stem-fission/5f4ab8b5a12427bba01634497e80f1692f2d6693/")
            with urllib.request.urlopen(base + name, timeout=120) as src, path.open("xb") as dst:
                limit = 1650000000 if name.endswith(".pt") else 100000
                while part := src.read(1024 * 1024):
                    limit -= len(part)
                    if limit < 0:
                        raise ValueError("Oversized Stem Fission download")
                    dst.write(part)
        with path.open("rb") as f:
            if hashlib.file_digest(f, "sha256").hexdigest() != expected:
                raise ValueError(f"Incorrect Stem Fission file: {name}")
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(directory))
    return directory


def cpu_blocks():
    # Two padded 3x3 convolutions need two context frames on each side.
    # Frequency attention is independent per frame. Never split a time sequence.
    from stem_fission.separator import SpectralEncoder, SpectralDecoder, TransformerBlock

    def tiled(fn, axis, out_axis):
        def call(self, x):
            n = x.size(axis)
            result = []
            for i in range(0, n, 32):
                lo, hi = max(i - 2, 0), min(n, i + 34)
                y = fn(self, x.narrow(axis, lo, hi - lo))
                result.append(y.narrow(out_axis, i - lo, min(32, n - i)).contiguous())
            return torch.cat(result, dim=out_axis)
        return call

    SpectralEncoder.forward = tiled(SpectralEncoder.forward, 2, 1)
    SpectralDecoder.forward = tiled(SpectralDecoder.forward, 1, 2)
    original = TransformerBlock.forward

    def process(self, x, rotary):
        return torch.cat([original(self, part, rotary) for part in x.split(32, dim=0)], 0)
    TransformerBlock.forward = process


def depthwise(conv, x):
    # Without oneDNN, Torch convolves hundreds of channels one after the other. These
    # kernels have at most nine taps, so adding shifted copies is many times faster.
    taps, pad, stride = conv.kernel_size[0], conv.padding[0], conv.stride[0]
    x = torch.nn.functional.pad(x, (pad, pad))
    span = (x.size(2) - taps) // stride * stride + 1
    y = conv.bias[:, None].expand(x.size(0), -1, (span - 1) // stride + 1).clone()
    for i in range(taps):
        y.addcmul_(x[:, :, i:i + span:stride], conv.weight[:, :, i:i + 1].squeeze(1))
    return y


@cache
def fission(device):
    directory = small_files()
    from stem_fission import StemSeparator
    if device == "cpu":
        cpu_blocks()
    separator = StemSeparator.from_pretrained("v1-Small", device=device, quality="medium", weights_dir=directory)
    if device == "cpu":
        for network in separator.separators.values():
            for layer in network.modules():
                if isinstance(layer, torch.nn.Conv1d) and layer.groups == layer.in_channels > 1:
                    layer.forward = partial(depthwise, layer)
    return separator


def save_tail(root, sources, frames):
    # Same sample clock as the station decoder. Resample an extra second of context.
    from scipy.signal import resample_poly
    first = frames - 20 * 48000
    start = max(0, first // 48000 - 1)
    part = torch.cat([sources[key][:, start * 44100:] for key in ("vocals", "bass")])
    data = resample_poly(part.numpy(), 160, 147, axis=1)
    data = data[:, first - start * 48000:frames - start * 48000]
    if data.shape != (4, 960000) or not np.isfinite(data).all():
        raise ValueError("Invalid stem tail")
    with (root / "tail.pcm").open("wb") as out:
        out.write(first.to_bytes(8, "little"))
        np.rint(np.clip(data.T, -1, 1) * 32767).astype("<i2").tofile(out)


@cache
def networks():
    if SMALL:
        model = None
    elif LEGACY:
        from demucs.pretrained import get_model
        model = get_model("htdemucs")
    else:
        # HTDemucs is a single-model bag. Load the exact verified file without
        # a second lookup of a floating revision or automatic legacy fallback.
        from demucs.hf import load_safetensors_model
        model = BagOfModels([load_safetensors_model(weights())])
    return (None if SMALL else model.cpu().eval(),
            load_pretrained_model(model_name="harmonix-fold0", device="cpu"))


class Segments:
    """Demucs submits all splits, then consumes the futures in order. Stay single-threaded
    here: Torch already has its share of the server's thread budget."""
    def __init__(self, advance):
        self.advance = advance
        self.total = self.done = 0

    def shutdown(self, wait=True, cancel_futures=False):
        # Demucs 4.1 shuts down the executor on failure. No background jobs here.
        pass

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
    rate = 44100
    raw = root / "mix.f32"
    if raw.is_file():
        import torchaudio
        samples = np.fromfile(raw, dtype="<f4").reshape(-1, 2)
        frames = len(samples)
        wave = torchaudio.functional.resample(torch.from_numpy(samples.T.copy()), 48000, rate)
        del samples
    elif LEGACY:
        # Preserve the old torchaudio fallback on installations that still have it.
        from demucs.separate import load_track
        wave = load_track(path, 2, rate)
    else:
        wave = AudioFile(path).read(streams=0, channels=2, samplerate=rate)
    if not 29 <= wave.shape[1] / rate <= 601:
        raise ValueError("Unexpected duration")
    ref = wave.mean(0)
    std = ref.std().clamp_min(1e-7)
    separation = time.monotonic()

    def separate():
        report("separating", 5)
        if SMALL:
            separator = fission(device)
            total = 1 + (wave.shape[1] + 4 * rate - 1) // (4 * rate)
            done = 0

            def progress(*_):
                nonlocal done
                done += 1
                report("separating", min(65, 5 + 60 * done // total))
            with separator.encoder.register_forward_hook(progress):
                return separator.separate(wave, rate)
        pool = Segments(lambda n, total: report("separating", 5 + 60 * n // total))
        values = apply_model(model, ((wave - ref.mean()) / std)[None], device=device,
                           shifts=0, split=True, pool=pool)[0] * std + ref.mean()
        return dict(zip(model.sources, values))

    sources = None
    try:
        sources = separate()
    except RuntimeError:
        if device != "cuda":
            raise
        # Retry the same recording on the CPU if a GPU operation fails or runs out of VRAM.
        device = "cpu"
        os.environ["RUSTYCAST_DEEP_DEVICE"] = "cpu"
        if SMALL:
            fission.cache_clear()
        else:
            model.cpu()
    if sources is None:
        torch.cuda.empty_cache()
        sources = separate()
    features = time.monotonic()
    report("spectrogram", 66)
    stems = root / "demix" / "htdemucs" / "track"
    stems.mkdir(parents=True)
    if raw.is_file():
        save_tail(root, sources, frames)
    for name, stem in sources.items():
        sf.write(stems / (name + ".wav"), stem.numpy().T, rate)
    voice = intervals(sources["vocals"].numpy(), wave.numpy(), rate)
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
        if INSTALL_SMALL:
            probe = fission("cpu").separate(torch.zeros(2, 44100), 44100)
            if len(probe) != 4 or not all(torch.isfinite(v).all() for v in probe.values()):
                raise ValueError("Stem Fission test failed")
            raise SystemExit(0)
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

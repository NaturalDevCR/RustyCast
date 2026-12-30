"""Apply the inference-only changes to the pinned upstream wheels at build time."""
from pathlib import Path


def replace(path, old, new):
    target = Path(path)
    source = target.read_text()
    if source.count(old) != 1:
        raise ValueError(f"Review upstream change in {path} before packaging")
    target.write_text(source.replace(old, new))


# Do not pull in LAME, plotting, or sonification for a local inference worker.
replace("demucs/audio.py", "import lameenc\n", "")
replace("demucs/audio.py", "    encoder = lameenc.Encoder()", "    import lameenc\n    encoder = lameenc.Encoder()")
for name in ("visualize", "sonify"):
    line = f"from .{name} import {name}"
    replace("allin1/__init__.py", line + "\n", "")
    replace("allin1/analyze.py", f"{line} as _{name}\n", "")
    replace("allin1/analyze.py", f"  if {name}:\n", f"  if {name}:\n    {line} as _{name}\n")

# The sole librosa operation in inference is a unit conversion. Loading it also
# imports LLVM, which probes executable memory even with NUMBA_DISABLE_JIT=1.
helpers = "allin1/postprocessing/helpers.py"
replace(helpers, "import librosa\n", "")
replace(helpers, "librosa.frames_to_time(i_frames, sr=sample_rate, hop_length=hop_size)",
        "(i_frames * hop_size) / float(sample_rate)")

#!/bin/sh
# Build with the pinned NumPy and Torch headers in this exact interpreter.
set -eu
export PATH="$PWD/python/install/bin:$PATH" CC=gcc CXX=g++ NATTEN_N_WORKERS=2
export PIP_DISABLE_PIP_VERSION_CHECK=1 PIP_NO_BUILD_ISOLATION=1
python -m pip install --no-build-isolation --no-deps --require-hashes -r /src/deploy/deep/requirements.txt

# Use only madmom's code archive. The models submodule has a different license.
# madmom/__init__.py imports the models package even with no model files.
mkdir -p madmom/madmom/models
touch madmom/madmom/models/__init__.py
python -m pip install --no-build-isolation --no-deps ./madmom ./natten-0.17.1.tar.gz

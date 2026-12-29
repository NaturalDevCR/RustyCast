#!/bin/sh
# Writes the licenses of everything inside the executable to THIRD-PARTY-LICENSES.txt.
# Needs: cargo install --locked --features cli cargo-about, and `pnpm install` in web/.
set -eu
cd "$(dirname "$0")/.."
source_of() { # name of a crate
  cargo metadata --format-version 1 --locked |
    python3 -c 'import json, os, sys
print(next(os.path.dirname(p["manifest_path"]) for p in json.load(sys.stdin)["packages"] if p["name"] == sys.argv[1]))' "$1"
}
section() { # title, file
  printf '%s\n%s\n\n' "--------------------------------------------------------------------------------" "$1"
  cat "$2"
  printf '\n\n'
}
{
  echo "RustyCast contains the following works of others. THIRD-PARTY.md is a summary."
  echo
  cargo about generate licenses/notices.hbs
  section "LAME (https://lame.sourceforge.io)" "$(source_of mp3lame-sys)/lame/COPYING"
  section "GNU General Public License 3, which the LGPL 3 above refers to" licenses/GPL-3.0.txt
  section "Opus (https://opus-codec.org)" "$(source_of opusic-sys)/opus/COPYING"
  for p in svelte @lucide/svelte openapi-fetch uqr tailwindcss @fontsource-variable/geist; do
    if [ -e "web/node_modules/$p/LICENSE" ]; then
      section "$p (https://www.npmjs.com/package/$p)" "web/node_modules/$p/LICENSE"
    else
      section "$p (https://www.npmjs.com/package/$p)" "web/node_modules/$p/LICENSE.md"
    fi
  done
  section "YAMNet" crates/rustycast-media/assets/YAMNet-NOTICE.txt
  section "YAMNet license" crates/rustycast-media/assets/YAMNet-LICENSE.txt
} > THIRD-PARTY-LICENSES.txt

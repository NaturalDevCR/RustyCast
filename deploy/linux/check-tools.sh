#!/bin/sh
# Runs the real yt-dlp, FFmpeg and QuickJS with the restrictions of rustycast.service.
# Needs root, systemd, curl, unzip and xz. With the argument "youtube" it also asks YouTube.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
dir=/var/lib/rustycast-probe
unit=/etc/systemd/system/rustycast-probe.service
case $(uname -m) in
  x86_64) yt=yt-dlp_linux ff=linux64 js=qjs-linux-x86_64 ;;
  aarch64) yt=yt-dlp_linux_aarch64 ff=linuxarm64 js=qjs-linux-aarch64 ;;
  *) echo "unsupported processor" >&2; exit 1 ;;
esac
tmp=$(mktemp -d)
trap 'rm -rf "$tmp" "$dir" "$unit"; systemctl daemon-reload' EXIT
gh=https://github.com
curl -fsSL -o "$tmp/yt.zip" "$gh/yt-dlp/yt-dlp/releases/latest/download/$yt.zip"
# The tag "latest", not releases/latest: that one can be a dated build with other file names.
curl -fsSL -o "$tmp/ff.tar.xz" "$gh/yt-dlp/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-$ff-gpl.tar.xz"
curl -fsSL -o "$tmp/qjs" "$gh/quickjs-ng/quickjs/releases/latest/download/$js"

getent passwd rustycast >/dev/null || useradd --system --no-create-home --shell /usr/sbin/nologin rustycast
mkdir -p "$dir"
unzip -q "$tmp/yt.zip" -d "$dir/yt"
mv "$dir/yt/$yt" "$dir/yt/yt-dlp"
tar -xJf "$tmp/ff.tar.xz" -C "$dir" --strip-components=2 --wildcards '*/bin/ffmpeg' '*/bin/ffprobe'
install -m 755 "$tmp/qjs" "$dir/qjs"
cat > "$dir/probe" <<'EOF'
#!/bin/sh
set -eu
cd "$(dirname "$0")"
export HOME="$PWD"
# Each result goes through a variable: "set -e" ignores a failure inside echo or before "&&".
version=$(yt/yt-dlp --ignore-config --version)
echo "yt-dlp $version"
for codec in libopus libmp3lame aac libvorbis flac; do
  ./ffmpeg -nostdin -v error -y -f lavfi -i sine=duration=1 -c:a "$codec" -f matroska out.mka
done
codec=$(./ffprobe -v error -show_entries stream=codec_name -of csv=p=0 out.mka)
echo "ffmpeg and ffprobe: $codec"
echo 'console.log(6 * 7)' > test.js
answer=$(./qjs test.js)
[ "$answer" = 42 ]
echo "quickjs works"
if [ "${1:-}" = youtube ]; then
  start=$(date +%s)
  yt/yt-dlp --ignore-config --no-plugin-dirs --no-remote-components --no-js-runtimes \
    --js-runtimes "quickjs:$PWD/qjs" --ffmpeg-location "$PWD" --verbose --simulate \
    -f bestaudio --print 'youtube: %(acodec)s %(abr)s' -- 'https://www.youtube.com/watch?v=jNQXAC9IVRw'
  echo "seconds: $(($(date +%s) - start))"
fi
echo PROBE_OK
EOF
chmod 755 "$dir/probe"
chown -R rustycast: "$dir"
sed -e "s|^ExecStart=.*|ExecStart=$dir/probe ${1:-}|" \
  -e 's|^StateDirectory=.*|StateDirectory=rustycast-probe|' \
  -e 's|^Restart=.*|Restart=no|' \
  -e 's|^\[Service\]|[Service]\nType=oneshot|' "$here/rustycast.service" > "$unit"
systemctl daemon-reload
began=$(date '+%Y-%m-%d %H:%M:%S')
result=0
systemctl start rustycast-probe || result=$?
journalctl -u rustycast-probe --since "$began" --no-pager -o cat
[ "$result" = 0 ] && journalctl -u rustycast-probe --since "$began" -o cat | grep -q '^PROBE_OK$'

#!/bin/sh
# Installs or updates RustyCast on Linux with systemd (Debian 12, Ubuntu 24.04, or newer).
#
#   curl -fsSL https://raw.githubusercontent.com/NaturalDevCR/RustyCast/main/deploy/linux/install.sh | sudo sh
#
# Afterwards, `sudo rustycast-update` installs the latest version. It saves the database first, and
# returns to the version from before if the new one does not start.
#
#   rustycast-update v0.2.0                                          a certain version
#   sh install.sh --file rustycast-linux-x86_64.tar.gz               from a file, without checks
#   sh install.sh --uninstall                                        keeps /var/lib/rustycast
#
# Everything is inside main, so that nothing runs if the download is cut off.
set -eu

BASE="${RUSTYCAST_RELEASES:-https://github.com/NaturalDevCR/RustyCast/releases}"
BIN=/usr/local/bin/rustycast
UPDATER=/usr/local/sbin/rustycast-update
MIGRATOR=/usr/local/sbin/rustycast-migrate
UNIT=/etc/systemd/system/rustycast.service
DATA=/var/lib/rustycast
TMP=

say() { printf '%s\n' "$*"; }
fail() {
  printf 'Error: %s\n' "$*" >&2
  exit 1
}
cleanup() { [ -z "$TMP" ] || rm -rf "$TMP"; }
has() { command -v "$1" >/dev/null 2>&1; }

as_service() { runuser -u rustycast -- env RUSTYCAST_DATA_DIR="$DATA" "$@"; }

download() { # address, file
  if has curl; then
    curl -fsSL --proto-redir =https --retry 3 -o "$2" "$1"
  elif has wget; then
    wget -q -O "$2" "$1"
  else
    fail "curl or wget is needed"
  fi || fail "could not download $1"
}

healthy() {
  n=0
  while [ "$n" -lt 30 ]; do
    if systemctl is-active --quiet rustycast && as_service "$BIN" healthcheck >/dev/null 2>&1; then
      return 0
    fi
    n=$((n + 1))
    sleep 1
  done
  return 1
}

uninstall() {
  systemctl disable --now rustycast 2>/dev/null || true
  systemctl disable --now rustycast-sync.service 2>/dev/null || true
  rm -f /etc/systemd/system/rustycast-sync.service /var/lib/.rustycast-sync.json
  systemctl disable --now rustycast-migrate.socket 2>/dev/null || true
  rm -f /etc/systemd/system/rustycast-migrate.socket /etc/systemd/system/rustycast-migrate@.service
  rm -f /usr/local/lib/rustycast/transfer.py
  rm -f "$UNIT" "$BIN" "$BIN.previous" "$UPDATER" "$MIGRATOR"
  rm -rf /usr/local/share/doc/rustycast
  systemctl daemon-reload
  say "RustyCast has been removed. Your music, settings and backups are still in $DATA."
}

install_migrator() {
  # Releases before 0.19 do not include the migration helper.
  if [ -f "$1/migrate.py" ]; then
    install -m 755 "$1/migrate.py" "$MIGRATOR"
    if [ -f "$1/transfer.py" ]; then
      install -d /usr/local/lib/rustycast
      install -m 644 "$1/transfer.py" /usr/local/lib/rustycast/
      install -m 644 "$1/rustycast-migrate.socket" "$1/rustycast-migrate@.service" /etc/systemd/system/
      if [ -f "$1/rustycast-sync.service" ]; then
        install -m 644 "$1/rustycast-sync.service" /etc/systemd/system/
      fi
      systemctl daemon-reload
      if [ -x /usr/bin/openssl ] && /usr/bin/python3 -I -c 'import tomllib, ssl, sqlite3' 2>/dev/null; then
        systemctl enable --now --quiet rustycast-migrate.socket
        if [ -f "$1/rustycast-sync.service" ]; then
          systemctl enable --quiet rustycast-sync.service
          if [ -f /var/lib/.rustycast-sync.json ]; then
            systemctl restart rustycast-sync.service
          fi
        fi
      else
        say "For panel migration install Python 3.11+ and OpenSSL, then run the installer again."
      fi
    fi
  fi
}

put() { # new directory
  install -m 755 "$1/rustycast" "$BIN.new"
  mv -f "$BIN.new" "$BIN"
  install -m 755 "$1/install.sh" "$UPDATER"
  install_migrator "$1"
  install -m 644 "$1/rustycast.service" "$UNIT"
  install -d /usr/local/share/doc/rustycast
  install -m 644 "$1/LICENSE" "$1/THIRD-PARTY.md" "$1/THIRD-PARTY-LICENSES.txt" \
    /usr/local/share/doc/rustycast/
  systemctl daemon-reload
}

update() { # new directory
  old=$("$BIN" --version)
  new=$("$1/rustycast" --version)
  if [ "$old" = "$new" ] && [ -z "${FORCE:-}" ]; then
    install_migrator "$1"
    say "$old is already installed."
    return
  fi
  saved=
  if [ -e "$DATA/rustycast.db" ]; then
    saved=$(as_service "$BIN" backup) || fail "the database could not be saved, nothing was changed"
  fi
  mkdir "$TMP/old"
  cp -p "$BIN" "$TMP/old/rustycast"
  cp -p "$UNIT" "$TMP/old/rustycast.service"
  say "Updating from $old to $new"
  put "$1"
  if systemctl restart rustycast && healthy; then
    cp -p "$TMP/old/rustycast" "$BIN.previous"
    say "Done.${saved:+ The database from before is saved in $saved}"
    return
  fi

  say "The new version does not start. Returning to $old." >&2
  journalctl -u rustycast -n 20 --no-pager >&2 || true
  systemctl stop rustycast || true
  install -m 755 "$TMP/old/rustycast" "$BIN.new"
  mv -f "$BIN.new" "$BIN"
  install -m 644 "$TMP/old/rustycast.service" "$UNIT"
  systemctl daemon-reload
  [ -z "$saved" ] || as_service "$BIN" restore "$saved" >&2
  systemctl restart rustycast
  healthy || fail "$old does not start either, see: journalctl -u rustycast"
  fail "the update failed, $old is running again"
}

first_install() { # new directory
  if ! getent passwd rustycast >/dev/null; then
    useradd --system --user-group --home-dir "$DATA" --no-create-home --shell /usr/sbin/nologin rustycast
  fi
  put "$1"
  systemctl enable --quiet rustycast
  systemctl restart rustycast
  healthy || {
    journalctl -u rustycast -n 20 --no-pager >&2 || true
    fail "RustyCast does not start"
  }
  ip=$(hostname -I 2>/dev/null | cut -d ' ' -f 1)
  say ""
  say "$("$BIN" --version) is running."
  say ""
  say "  Panel:       http://${ip:-localhost}:8000"
  [ ! -e "$DATA/setup-code" ] || say "  Setup code:  $(cat "$DATA/setup-code")"
  say "  Music:       $DATA/media, or upload it in the panel"
  say "  Update:      sudo rustycast-update"
  say ""
}

main() {
  action=install
  file=
  version=
  while [ $# -gt 0 ]; do
    case "$1" in
      --file)
        [ $# -ge 2 ] || fail "--file needs the name of a file"
        file=$2
        shift
        ;;
      --migration-only|--uninstall)
        [ "$action" = install ] || fail "choose only one installer action"
        action=${1#--} ;;
      -h | --help)
        say "Usage: $0 [--migration-only] [--file FILE | VERSION] or --uninstall"
        exit
        ;;
      v[0-9]*) version=$1 ;;
      *) fail "unknown option $1" ;;
    esac
    shift
  done

  [ "$(id -u)" = 0 ] || fail "this needs root, for example with sudo"
  [ -d /run/systemd/system ] || fail "this needs a system with systemd, consider Docker instead"
  if [ "${action:-}" = uninstall ]; then
    uninstall
    return
  fi

  case "$(uname -m)" in
    x86_64 | amd64) arch=x86_64 ;;
    aarch64 | arm64) arch=aarch64 ;;
    *) fail "there is no version for $(uname -m)" ;;
  esac
  [ "$(getconf LONG_BIT)" = 64 ] || fail "a 64-bit system is needed"

  TMP=$(mktemp -d)
  trap cleanup EXIT
  trap 'exit 1' HUP INT TERM
  chmod 755 "$TMP"
  if [ -z "$file" ]; then
    name="rustycast-linux-$arch.tar.gz"
    if [ -n "$version" ]; then from="$BASE/download/$version"; else from="$BASE/latest/download"; fi
    file="$TMP/$name"
    say "Downloading $from/$name"
    download "$from/$name" "$file"
    download "$from/SHA256SUMS" "$TMP/SHA256SUMS"
    (cd "$TMP" && grep " \*\{0,1\}$name\$" SHA256SUMS | sha256sum -c --quiet -) ||
      fail "the download is damaged"
  fi
  mkdir "$TMP/new"
  tar -xzf "$file" -C "$TMP/new" --no-same-owner
  "$TMP/new/rustycast" --version >/dev/null ||
    fail "this version does not run here. Debian 12, Ubuntu 24.04, or newer is needed"

  if [ "$action" = migration-only ]; then
    if [ ! -x "$BIN" ] || [ ! -e "$UNIT" ] || [ ! -f "$TMP/new/transfer.py" ]; then
      fail "an existing systemd installation and a migration package are required"
    fi
    installed=$("$BIN" --version)
    package=$("$TMP/new/rustycast" --version)
    printf '%s\n' 'rustycast 0.19.0' "$installed" "$package" | sort -V -C ||
      fail "the migration helper needs RustyCast 0.19 or later and a matching or newer package"
    if [ ! -x /usr/bin/openssl ] || ! /usr/bin/python3 -I -c 'import tomllib, ssl, sqlite3'; then
      fail "install Python 3.11+ and OpenSSL first"
    fi
    install_migrator "$TMP/new"
    say "Migration helper updated. The radio service was not restarted."
    return
  fi
  if [ -x "$BIN" ] && [ -e "$UNIT" ]; then update "$TMP/new"; else first_install "$TMP/new"; fi
}

main "$@"

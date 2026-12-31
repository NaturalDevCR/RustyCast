#!/usr/bin/env bash
# Creates a container (LXC) or a virtual machine with RustyCast on Proxmox VE 8 or 9.
# Run it in the shell of the Proxmox server:
#
#   bash -c "$(curl -fsSL https://raw.githubusercontent.com/NaturalDevCR/RustyCast/main/deploy/proxmox/rustycast.sh)"
#
# It asks for what it needs. Without questions, for example:
#
#   RC_YES=1 RC_TYPE=lxc RC_STORAGE=local-lvm RC_IP=192.168.1.20/24 RC_GATEWAY=192.168.1.1 bash rustycast.sh
#
#   RC_TYPE      lxc or vm                    RC_BRIDGE   network bridge, vmbr0
#   RC_ID        number of the guest          RC_VLAN     VLAN tag, none
#   RC_NAME      host name, rustycast         RC_IP       dhcp, or an address like 192.168.1.20/24
#   RC_CPU       VM only, x86-64-v2-AES (default) or host
#   RC_CORES     processor cores, 2           RC_GATEWAY  gateway, for a fixed address
#   RC_MEMORY    MB, 512 (LXC) or 1024 (VM)   RC_DNS      DNS server, the one of Proxmox
#   RC_DISK      GB, 16                       RC_FFMPEG   1 also installs FFmpeg for rare formats
#   RC_STORAGE   storage for the disk         RC_SSH_KEY  file with public keys for the VM
#   RC_ISO_STORAGE  storage for the temporary cloud-init CD (VM only)
#   RC_RESUME_VM    ID of a stopped, empty RustyCast VM after a failed creation
#   RC_VERSION   version, like v0.1.0         RC_REF      branch or tag of the installer, main
#
# The VM installer temporarily puts a cloud-init CD on an ISO storage.
set -Eeuo pipefail

REPO=NaturalDevCR/RustyCast
RAW="${RUSTYCAST_RAW:-https://raw.githubusercontent.com/$REPO/${RC_REF:-main}}"
IMAGE_BASE="${RC_IMAGE_BASE:-https://cloud.debian.org/images/cloud/trixie/latest}"
IMAGE="debian-13-genericcloud-amd64.qcow2"
TITLE="RustyCast"
TMP=
CREATED=
SEED_PATH=
SEED_VOLUME=

say() { printf '\e[1m%s\e[0m\n' "$*"; }
fail() {
  printf '\e[31mError:\e[0m %s\n' "$*" >&2
  exit 1
}

finish() {
  local code=$?
  if [ -n "$SEED_PATH" ]; then
    # Never delete a CD which might still be in use.
    if [ -z "$SEED_VOLUME" ] || qm set "$RC_ID" --ide2 none,media=cdrom >/dev/null; then
      rm -f -- "$SEED_PATH" || printf 'Remove the temporary ISO %s manually.\n' "$SEED_PATH" >&2
    else
      printf 'Could not eject %s from VM %s. Eject it before removing the ISO.\n' "$SEED_VOLUME" "$RC_ID" >&2
      code=1
    fi
  fi
  [ -z "$TMP" ] || rm -rf "$TMP"
  if [ "$code" != 0 ] && [ -n "$CREATED" ]; then
    local tool=pct
    [ "$CREATED" = lxc ] || tool=qm
    printf '\nThe unfinished guest %s was kept, so that you can look at it. To remove it:\n  %s stop %s; %s destroy %s\n' \
      "$RC_ID" "$tool" "$RC_ID" "$tool" "$RC_ID" >&2
  fi
  exit "$code"
}

interactive() { [ -z "${RC_YES:-}" ]; }

ask() { # variable, question
  local answer
  answer=$(whiptail --title "$TITLE" --inputbox "$2" 10 68 "${!1}" 3>&1 1>&2 2>&3) || exit 1
  printf -v "$1" '%s' "$answer"
}

choose() { # variable, question, then tag and text of each option
  local name=$1 question=$2 answer
  shift 2
  answer=$(whiptail --title "$TITLE" --menu "$question" 16 74 6 "$@" 3>&1 1>&2 2>&3) || exit 1
  printf -v "$name" '%s' "$answer"
}

pick_storage() { # variable, content type, question
  [ -z "${!1}" ] || [ "$2" = iso ] || return 0
  local names=() options=() name type status free
  while read -r name type status _ _ free _; do
    [ "$status" = active ] || continue
    [ -z "${!1}" ] || [ "$name" = "${!1}" ] || continue
    names+=("$name")
    options+=("$name" "$type, $((free / 1048576)) GB free")
  done < <(pvesm status -content "$2" | tail -n +2)
  [ ${#names[@]} -gt 0 ] || fail "no storage accepts the content \"$2\", see Datacenter > Storage"
  if [ ${#names[@]} = 1 ] || ! interactive; then
    printf -v "$1" '%s' "${names[0]}"
  else
    choose "$1" "$3" "${options[@]}"
  fi
}

check_empty_vm() {
  local config
  [ "$(qm status "$RC_ID")" = 'status: stopped' ] || fail "VM $RC_ID must exist and be stopped"
  config=$(qm config "$RC_ID") || fail "cannot inspect VM $RC_ID"
  grep -qx 'tags: rustycast' <<<"$config" || fail "VM $RC_ID is not an unfinished RustyCast VM"
  if grep -vx 'ide2: none,media=cdrom' <<<"$config" |
      grep -E '^((ide|scsi|sata|virtio|unused|efidisk|tpmstate)[0-9]+|lock|template):' >/dev/null; then
    fail "VM $RC_ID has disks, is locked or is a template. Refusing to resume"
  fi
  RC_NAME=$(awk '$1 == "name:" { print $2 }' <<<"$config")
}

number() { # name, value, least
  if ! [[ "$2" =~ ^[0-9]{1,9}$ ]] || [ "$2" -lt "$3" ]; then
    fail "$1 must be a number from $3, not \"$2\""
  fi
}

validate() {
  number RC_ID "$RC_ID" 100
  if [ -n "$RC_RESUME_VM" ]; then
    check_empty_vm
  elif pct status "$RC_ID" >/dev/null 2>&1 || qm status "$RC_ID" >/dev/null 2>&1; then
    fail "there already is a guest $RC_ID"
  fi
  if [ "$RC_TYPE" = vm ] && [ -z "$RC_RESUME_VM" ]; then
    case "$RC_CPU" in
      x86-64-v2-AES|host) ;;
      *) fail "RC_CPU must be x86-64-v2-AES or host" ;;
    esac
  fi
  number RC_CORES "$RC_CORES" 1
  number RC_MEMORY "$RC_MEMORY" 256
  number RC_DISK "$RC_DISK" 4
  [[ "$RC_NAME" =~ ^[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?$ ]] || fail "\"$RC_NAME\" is not a host name"
  [[ "$RC_BRIDGE" =~ ^[A-Za-z0-9_.-]+$ ]] || fail "\"$RC_BRIDGE\" is not a bridge"
  [ -z "$RC_VLAN" ] || number RC_VLAN "$RC_VLAN" 1
  if [ "$RC_IP" != dhcp ]; then
    [[ "$RC_IP" =~ ^[0-9]+(\.[0-9]+){3}/[0-9]+$ ]] || fail "write the address like 192.168.1.20/24, or dhcp"
    [[ "$RC_GATEWAY" =~ ^[0-9]+(\.[0-9]+){3}$ ]] || fail "a fixed address needs a gateway"
  fi
  [ -z "$RC_DNS" ] || [[ "$RC_DNS" =~ ^[0-9a-fA-F.:]+$ ]] || fail "\"$RC_DNS\" is not the address of a DNS server"
  [ -z "$RC_VERSION" ] || [[ "$RC_VERSION" =~ ^v[0-9A-Za-z.-]+$ ]] || fail "\"$RC_VERSION\" is not a version"
  [ -z "$RC_SSH_KEY" ] || [ -r "$RC_SSH_KEY" ] || fail "$RC_SSH_KEY cannot be read"
}

settings() {
  : "${RC_TYPE:=}" "${RC_ID:=}" "${RC_NAME:=rustycast}" "${RC_CORES:=2}" "${RC_MEMORY:=}" "${RC_DISK:=16}"
  : "${RC_STORAGE:=}" "${RC_TEMPLATES:=}" "${RC_BRIDGE:=vmbr0}" "${RC_VLAN:=}" "${RC_IP:=dhcp}"
  : "${RC_GATEWAY:=}" "${RC_DNS:=}" "${RC_FFMPEG:=}" "${RC_SSH_KEY:=}" "${RC_VERSION:=}"
  : "${RC_CPU:=x86-64-v2-AES}" "${RC_ISO_STORAGE:=}" "${RC_RESUME_VM:=}"
  if [ -n "$RC_RESUME_VM" ]; then
    if [ "${RC_TYPE:-vm}" != vm ] || [ "${RC_ID:-$RC_RESUME_VM}" != "$RC_RESUME_VM" ]; then
      fail "RC_RESUME_VM conflicts with RC_TYPE or RC_ID"
    fi
    RC_TYPE=vm
    RC_ID=$RC_RESUME_VM
  fi
  local mode=default
  if interactive; then
    [ -t 0 ] || fail "there is no terminal for questions, set RC_YES=1 and the options you need"
    [ -n "$RC_TYPE" ] || choose RC_TYPE "Where should RustyCast run?" \
      lxc "Container: light, recommended" \
      vm "Virtual machine: isolated, needs more memory"
    choose mode "Which settings?" default "Default" advanced "Choose everything"
  fi
  : "${RC_TYPE:=lxc}"
  [ "$RC_TYPE" = lxc ] || [ "$RC_TYPE" = vm ] || fail "RC_TYPE must be lxc or vm"
  [ -n "$RC_ID" ] || RC_ID=$(pvesh get /cluster/nextid)
  if [ -z "$RC_MEMORY" ]; then
    if [ "$RC_TYPE" = lxc ]; then RC_MEMORY=512; else RC_MEMORY=1024; fi
  fi
  if [ "$mode" = advanced ]; then
    if [ -z "$RC_RESUME_VM" ]; then
      ask RC_ID "Number of the guest"
      ask RC_NAME "Host name"
      ask RC_CORES "Processor cores"
      if [ "$RC_TYPE" = vm ]; then
        choose RC_CPU "CPU type for the new VM" \
          x86-64-v2-AES "Compatible across different hosts (default)" \
          host "Host features, use similar CPUs for live migration"
      fi
      ask RC_MEMORY "Memory in MB"
      ask RC_BRIDGE "Network bridge"
      ask RC_VLAN "VLAN tag, empty for none"
    fi
    ask RC_DISK "Disk in GB, with room for the music"
    ask RC_IP "Address: dhcp, or one like 192.168.1.20/24"
    if [ "$RC_IP" != dhcp ]; then
      ask RC_GATEWAY "Gateway"
      ask RC_DNS "DNS server, empty for the one of Proxmox"
    fi
    if whiptail --title "$TITLE" --defaultno --yesno \
      "Install FFmpeg too?\n\nIt is only needed for rare formats like WMA or APE, and takes about 500 MB." 11 68; then
      RC_FFMPEG=1
    fi
    [ "$RC_TYPE" = lxc ] || ask RC_SSH_KEY "File with public SSH keys that may enter, empty for none"
  fi
  if [ "$RC_TYPE" = lxc ]; then
    pick_storage RC_STORAGE rootdir "Storage for the disk"
    pick_storage RC_TEMPLATES vztmpl "Storage for the Debian template"
  else
    pick_storage RC_STORAGE images "Storage for the disk"
    pick_storage RC_ISO_STORAGE iso "Storage for the temporary cloud-init CD"
  fi
  validate
  if [ -n "$RC_RESUME_VM" ]; then
    if interactive; then
      whiptail --title "$TITLE" --yesno "Resume empty VM $RC_ID, $RC_NAME?

Keep the existing CPU, memory and network adapter.
Install Debian on a new ${RC_DISK} GB disk on $RC_STORAGE, address $RC_IP." 12 68 || exit 1
    fi
    return 0
  fi
  if interactive; then
    whiptail --title "$TITLE" --yesno "Create this?

$([ "$RC_TYPE" = lxc ] && echo Container || echo "Virtual machine ($RC_CPU)") $RC_ID, $RC_NAME
$RC_CORES cores, $RC_MEMORY MB of memory, $RC_DISK GB on $RC_STORAGE
Network $RC_BRIDGE${RC_VLAN:+, VLAN $RC_VLAN}, address $RC_IP" 14 68 || exit 1
  fi
}

create_lxc() {
  local major=$1 debian=12 template net="name=eth0,bridge=$RC_BRIDGE,ip=$RC_IP"
  # The template of Debian 13 needs Proxmox VE 9, or the latest updates of 8.
  [ "$major" -lt 9 ] || debian=13
  [ "$RC_IP" = dhcp ] || net+=",gw=$RC_GATEWAY"
  [ -z "$RC_VLAN" ] || net+=",tag=$RC_VLAN"

  say "Looking for the template of Debian $debian"
  pveam update >/dev/null || true
  # Proxmox lists templates for ARM as well.
  template=$(pveam available -section system | awk -v d="debian-$debian-standard" 'index($2, d) == 1 && /_amd64\./ { print $2 }' |
    sort -V | tail -n 1)
  [ -n "$template" ] || fail "Proxmox offers no template for Debian $debian, check the Internet connection"
  if ! pveam list "$RC_TEMPLATES" | grep -qF "vztmpl/$template"; then
    pveam download "$RC_TEMPLATES" "$template"
  fi

  say "Creating container $RC_ID"
  local more=()
  [ -z "$RC_DNS" ] || more+=(--nameserver "$RC_DNS")
  pct create "$RC_ID" "$RC_TEMPLATES:vztmpl/$template" --hostname "$RC_NAME" --ostype debian \
    --cores "$RC_CORES" --memory "$RC_MEMORY" --swap 512 --rootfs "$RC_STORAGE:$RC_DISK" --net0 "$net" \
    --unprivileged 1 --features nesting=1 --onboot 1 --timezone host --tags rustycast ${more[@]+"${more[@]}"}
  CREATED=lxc
  pct start "$RC_ID"

  say "Waiting for the network"
  local n=0
  until pct exec "$RC_ID" -- getent hosts github.com >/dev/null 2>&1; do
    n=$((n + 1))
    [ "$n" -lt 60 ] || fail "the container has no Internet connection, check the bridge, VLAN and address"
    sleep 1
  done

  say "Installing"
  local packages=(ca-certificates curl python3 openssl)
  [ -z "$RC_FFMPEG" ] || packages+=(ffmpeg)
  local inside=(pct exec "$RC_ID" -- env LC_ALL=C DEBIAN_FRONTEND=noninteractive)
  "${inside[@]}" apt-get update -qq
  "${inside[@]}" apt-get install -y -qq --no-install-recommends "${packages[@]}" >/dev/null
  pct push "$RC_ID" "$TMP/install.sh" /root/install.sh
  "${inside[@]}" ${RUSTYCAST_RELEASES:+"RUSTYCAST_RELEASES=$RUSTYCAST_RELEASES"} \
    sh /root/install.sh ${RC_VERSION:+"$RC_VERSION"} >"$TMP/log" 2>&1 || {
    cat "$TMP/log" >&2
    fail "the installation failed"
  }
  pct exec "$RC_ID" -- rm /root/install.sh
  # The console of Proxmox opens without asking for a user. Whoever may use it can do so anyway with
  # `pct enter`, and root has no password for other ways in.
  # shellcheck disable=SC2016
  "${inside[@]}" sh -c 'd=/etc/systemd/system/container-getty@.service.d
    mkdir -p $d
    printf "[Service]\nExecStart=\nExecStart=-/sbin/agetty --autologin root --noclear --keep-baud tty%%I 115200,38400,9600 \$TERM\n" >$d/autologin.conf
    systemctl daemon-reload
    systemctl restart container-getty@1 container-getty@2' || say "The console will ask for a user"
  ADDRESS=$(pct exec "$RC_ID" -- hostname -I | awk '{ print $1 }')
  CODE=$(pct exec "$RC_ID" -- cat /var/lib/rustycast/setup-code)
}

# Files for the first start of the VM. cloud-init reads them from a CD.
write_seed() { # directory
  local dns=$RC_DNS list="ca-certificates, curl, python3, openssl, qemu-guest-agent"
  [ -n "$dns" ] || dns=$(awk '$1 == "nameserver" { print $2; exit }' /etc/resolv.conf)
  [ -z "$RC_FFMPEG" ] || list+=", ffmpeg"
  printf 'instance-id: rustycast-%s\nlocal-hostname: %s\n' "$RC_ID-$(date +%s)" "$RC_NAME" >"$1/meta-data"
  {
    printf 'version: 2\nethernets:\n  lan:\n    match: { name: "e*" }\n'
    if [ "$RC_IP" = dhcp ]; then
      printf '    dhcp4: true\n'
    else
      printf '    addresses: [%s]\n    routes: [{ to: 0.0.0.0/0, via: %s }]\n' "$RC_IP" "$RC_GATEWAY"
      printf '    nameservers: { addresses: ["%s"] }\n' "$dns"
    fi
  } >"$1/network-config"
  {
    printf '#cloud-config\ntimezone: %s\n' "$(timedatectl show -p Timezone --value 2>/dev/null || echo Etc/UTC)"
    if [ -n "$RC_SSH_KEY" ]; then
      printf 'ssh_authorized_keys:\n'
      # JSON strings are valid YAML, whatever the comment of a key contains.
      grep -E '^(ssh-|ecdsa-|sk-)' "$RC_SSH_KEY" | perl -MJSON::PP -ne \
        'chomp; print "  - ", JSON::PP->new->allow_nonref->encode($_), "\n"'
    fi
    printf 'package_update: true\npackages: [%s]\n' "$list"
    printf 'write_files:\n  - path: /root/install.sh\n    encoding: b64\n    content: %s\n' \
      "$(base64 <"$TMP/install.sh" | tr -d '\n')"
    printf 'runcmd:\n  - systemctl start qemu-guest-agent\n'
    printf '  - if %ssh /root/install.sh %s >/root/install.log 2>&1; then touch /run/rustycast-ok; fi\n' \
      "${RUSTYCAST_RELEASES:+RUSTYCAST_RELEASES=$RUSTYCAST_RELEASES }" "$RC_VERSION"
    # From now on the machine is a normal Debian, and the CD is not needed any more.
    printf '  - rm -f /root/install.sh\n  - touch /etc/cloud/cloud-init.disabled /run/rustycast-done\n'
  } >"$1/user-data"
}

in_vm() { # command, prints what it prints
  qm guest exec "$RC_ID" --timeout 20 -- "$@" 2>/dev/null | perl -MJSON::PP -0777 -ne \
    '$r = decode_json($_); print $r->{"out-data"} // ""; exit($r->{exitcode} ? 1 : 0)'
}

create_vm() {
  local net="virtio,bridge=$RC_BRIDGE" kind format="" n=0
  [ -z "$RC_VLAN" ] || net+=",tag=$RC_VLAN"
  kind=$(pvesm status -storage "$RC_STORAGE" | awk 'NR == 2 { print $2 }')
  # Files need this format for snapshots. The other kinds of storage have their own.
  case "$kind" in dir | nfs | cifs | glusterfs) format=",format=qcow2" ;; esac

  say "Downloading Debian 13"
  curl -fL --proto-redir =https --progress-bar -o "$TMP/$IMAGE" "$IMAGE_BASE/$IMAGE"
  curl -fsSL --proto-redir =https -o "$TMP/SHA512SUMS" "$IMAGE_BASE/SHA512SUMS"
  (cd "$TMP" && grep " $IMAGE\$" SHA512SUMS | sha512sum -c --quiet -) || fail "the download is damaged"
  mkdir "$TMP/seed"
  write_seed "$TMP/seed"
  genisoimage -quiet -output "$TMP/seed.iso" -volid cidata -joliet -rock \
    "$TMP/seed/user-data" "$TMP/seed/meta-data" "$TMP/seed/network-config"

  # qm needs a Proxmox volume ID for a CD. Let pvesm resolve custom ISO directories.
  local template
  template=$(pvesm path "$RC_ISO_STORAGE:iso/rustycast-$RC_ID-XXXXXX.iso")
  SEED_PATH=$(mktemp -- "$template") || fail "cannot create an ISO on $RC_ISO_STORAGE"
  cat "$TMP/seed.iso" >"$SEED_PATH" || fail "cannot write the ISO on $RC_ISO_STORAGE"
  if [ -n "$RC_RESUME_VM" ]; then
    say "Resuming virtual machine $RC_ID"
    check_empty_vm
  else
    say "Creating virtual machine $RC_ID"
    qm create "$RC_ID" --name "$RC_NAME" --ostype l26 --cores "$RC_CORES" --cpu "$RC_CPU" \
      --memory "$RC_MEMORY" --net0 "$net" --scsihw virtio-scsi-single --agent enabled=1 --serial0 socket \
      --onboot 1 --tags rustycast
    CREATED=vm
  fi
  SEED_VOLUME="$RC_ISO_STORAGE:iso/${SEED_PATH##*/}"
  qm set "$RC_ID" --scsi0 "$RC_STORAGE:0,import-from=$TMP/$IMAGE,discard=on,iothread=1$format" \
    --ide2 "$SEED_VOLUME,media=cdrom" --boot order=scsi0 >/dev/null
  qm resize "$RC_ID" scsi0 "${RC_DISK}G" >/dev/null
  qm start "$RC_ID"

  say "Installing, this takes a few minutes"
  until in_vm test -e /run/rustycast-done >/dev/null 2>&1; do
    n=$((n + 1))
    [ "$n" -lt 180 ] || fail "the virtual machine did not finish within 15 minutes, look at its console"
    sleep 5
  done
  in_vm test -e /run/rustycast-ok >/dev/null || {
    in_vm cat /root/install.log >&2 || true
    fail "the installation failed"
  }
  ADDRESS=$(in_vm hostname -I | awk '{ print $1 }')
  CODE=$(in_vm cat /var/lib/rustycast/setup-code)
  CREATED=
}

main() {
  local tool version major enter
  [ "$(id -u)" = 0 ] || fail "this needs root, use the shell of the Proxmox server"
  for tool in pveversion pct qm pvesm pveam pvesh curl perl; do
    command -v "$tool" >/dev/null || fail "this is not a Proxmox VE server, there is no $tool"
  done
  [ "$(uname -m)" = x86_64 ] || fail "only Proxmox VE on x86-64 is supported"
  version=$(pveversion | sed -n 's|^pve-manager/\([0-9]*\).*|\1|p')
  major=${version:-0}
  [ "$major" -ge 8 ] || fail "Proxmox VE 8 or newer is needed"

  trap finish EXIT
  trap 'exit 1' HUP INT TERM
  settings
  # Images need more room than /tmp may have.
  TMP=$(mktemp -d /var/tmp/rustycast.XXXXXX)
  curl -fsSL --proto-redir =https -o "$TMP/install.sh" "$RAW/deploy/linux/install.sh" ||
    fail "could not download $RAW/deploy/linux/install.sh"

  if [ "$RC_TYPE" = lxc ]; then
    create_lxc "$major"
    enter="pct enter $RC_ID"
  else
    create_vm
    enter="qm guest passwd $RC_ID debian   (sets a password for the console)"
  fi

  say ""
  say "RustyCast is running."
  cat <<END

  Panel:       http://$ADDRESS:8000
  Setup code:  $CODE
  Enter:       $enter
  Update:      $([ "$RC_TYPE" = lxc ] && echo "pct exec $RC_ID -- /usr/local/sbin/rustycast-update" || echo "sudo rustycast-update, inside")

END
}

main "$@"

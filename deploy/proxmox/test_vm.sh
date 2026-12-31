#!/usr/bin/env bash
# Exercise the installer on Linux with real cloud-init ISOs and simulated Proxmox commands.
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export work RC_TYPE=vm RC_ID=122 RC_YES=1 RC_STORAGE=thin
mkdir "$work/custom iso"
echo keep >"$work/custom iso/other.iso"

id() { echo 0; }
uname() { echo x86_64; }
pveversion() { echo pve-manager/9.0; }
pvesh() { echo 123; }
pct() { return 1; }
pveam() { return 1; }
cat() {
  if [ "$scenario" = full ] && [[ "$1" = */seed.iso ]]; then
    command cat "$@" >/dev/full
  else
    command cat "$@"
  fi
}
curl() {
  while [ "$1" != -o ]; do shift; done
  case "$2" in
    */SHA512SUMS) (cd "${2%/*}" && sha512sum -- *.qcow2 >SHA512SUMS) ;;
    *) echo fixture >"$2" ;;
  esac
}
pvesm() {
  case "$*" in
    'status -storage thin') printf 'Name Type Status\nthin lvmthin active\n' ;;
    'status -content iso')
      echo 'Name Type Status Total Used Available %'
      echo 'offline dir inactive 0 0 0 -'
      if [ "$scenario" != missing ]; then echo 'pool dir active 2000 0 2000 0%'; fi ;;
    'path pool:iso/'*) echo "$work/custom iso/${2##*/}" ;;
    *) return 1 ;;
  esac
}
qm() {
  echo "$*" >>"$work/calls"
  case "$1" in
    status)
      [ -n "${RC_RESUME_VM:-}" ] || return 1
      if [ "$scenario" = running ]; then echo 'status: running'; else echo 'status: stopped'; fi ;;
    config)
      echo 'name: rustycast'
      echo 'ide2: none,media=cdrom'
      if [ "$scenario" != untagged ]; then echo 'tags: rustycast'; fi
      if [ "$scenario" = disk ]; then echo 'scsi0: thin:vm-122-disk-0'; fi
      if [ "$scenario" = unused ]; then echo 'unused0: thin:vm-122-disk-0'; fi ;;
    set)
      while [ "$#" -gt 0 ] && [ "$1" != --ide2 ]; do shift; done
      case "$2" in
        none,media=cdrom)
          [ "$scenario" != stuck ] || return 1
          rm -f "$work/mounted" ;;
        pool:iso/*.iso,media=cdrom)
          local iso
          iso=$(pvesm path "${2%%,*}")
          isoinfo -R -i "$iso" -x /user-data >"$work/cloud"
          grep -q '^#cloud-config' "$work/cloud"
          echo "$iso" >"$work/mounted" ;;
        *) echo "ide2: unable to associate path '$2' to any storage" >&2; return 1 ;;
      esac ;;
    start) test -s "$(cat "$work/mounted")" && [ "$scenario" != failure ] ;;
    guest) echo '{"exitcode":0,"out-data":"fixture"}' ;;
    create|resize) return 0 ;;
    *) return 1 ;;
  esac
}
export -f id uname pveversion pvesh pct pveam cat curl pvesm qm
for scenario in fresh host badcpu missing full invalid failure resume running disk unused untagged stuck; do
  export scenario
  unset RC_RESUME_VM RC_ISO_STORAGE RC_CPU
  export RC_TYPE=vm RC_ID=122
  case "$scenario" in
    resume|running|disk|unused|untagged) unset RC_TYPE RC_ID; export RC_RESUME_VM=122 ;;
    host) export RC_CPU=host ;;
    badcpu) export RC_CPU=bad ;;
    invalid) export RC_ISO_STORAGE=thin ;;
  esac
  : >"$work/calls"
  code=0
  bash "$(dirname "$0")/rustycast.sh" >"$work/log" 2>&1 || code=$?
  case "$scenario" in
    fresh|host|resume)
      if [ "$code" != 0 ]; then cat "$work/log"; exit 1; fi
      grep -q '^start 122$' "$work/calls"
      if [ "$scenario" != resume ]; then grep -q -- "--cpu ${RC_CPU:-x86-64-v2-AES} " "$work/calls"; fi
      if [ "$scenario" = resume ]; then ! grep -q '^create ' "$work/calls" || exit 1; fi ;;
    failure|stuck) test "$code" != 0; grep -q '^start ' "$work/calls" ;;
    *) test "$code" != 0; ! grep -Eq '^(create|set|resize|start|destroy) ' "$work/calls" || exit 1 ;;
  esac
  test "$(cat "$work/custom iso/other.iso")" = keep
  if [ "$scenario" = stuck ]; then
    test -s "$(cat "$work/mounted")"
    ! grep -q 'qm destroy' "$work/log" || exit 1
  else
    test ! -e "$work/mounted"
    test "$(ls -A "$work/custom iso")" = other.iso
  fi
  echo "$scenario passed"
done

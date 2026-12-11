#!/usr/bin/env bash
# QEMU + OVMF tests against disposable virtual disks. Never touches real disks.
#   test-vm.sh boot ISO                      ISO boots to the live environment (serial marker)
#   test-vm.sh install ISO FIXTURE PLANFILE  unattended install (test-hook ISO), then boot the disk
# Fixtures (linux/out/vm/*.qcow2) are created by `test-vm.sh fixtures`.
# Results: linux/out/test-results/*.log; 'vm-passed' is written only when every run passed.
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"
vm="$DMON_OUT/vm"; res="$DMON_OUT/test-results"; mkdir -p "$vm" "$res"
ovmf_code=/usr/share/edk2/x64/OVMF_CODE.4m.fd; ovmf_vars=/usr/share/edk2/x64/OVMF_VARS.4m.fd
[[ -f $ovmf_code ]] || die "OVMF missing (sudo pacman -S edk2-ovmf)"
accel=(-machine q35); [[ -w /dev/kvm ]] && accel=(-machine q35,accel=kvm -cpu host)

qemu() { # qemu <log> <timeout> args...
  local log=$1 t=$2; shift 2
  cp "$ovmf_vars" "$vm/vars.fd"
  timeout "$t" qemu-system-x86_64 "${accel[@]}" -m 4096 -smp 2 -nographic \
    -drive if=pflash,format=raw,readonly=on,file="$ovmf_code" -drive if=pflash,format=raw,file="$vm/vars.fd" \
    -serial "file:$log" -monitor none -netdev user,id=n -device virtio-net,netdev=n "$@" || true
}

fixtures() {
  qemu-img create -f qcow2 "$vm/empty.qcow2" 40G >/dev/null
  qemu-img create -f qcow2 "$vm/small.qcow2" 12G >/dev/null
  # windows-style layout + free space, written with sfdisk into a raw image (no root needed)
  truncate -s 80G "$vm/windows.raw"
  sfdisk -q "$vm/windows.raw" <<'L'
label: gpt
size=260MiB, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI system partition"
size=16MiB, type=E3C9E316-0B5C-4DB8-817D-F92DF00215AE, name="Microsoft reserved"
size=40GiB, type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7, name="Basic data"
size=600MiB, type=DE94BBA4-06D1-4D40-A16A-BFD50179D6AC, name="Recovery"
L
  qemu-img convert -O qcow2 "$vm/windows.raw" "$vm/windows.qcow2" && rm -f "$vm/windows.raw"
  qemu-img create -f qcow2 "$vm/external.qcow2" 40G >/dev/null
  qemu-img create -f qcow2 "$vm/internal.qcow2" 40G >/dev/null
  say "fixtures in $vm"
}

boot_iso() {
  local iso=$1 log="$res/boot-$(date +%s).log"
  say "booting $iso (UEFI) - waiting for DMON-LIVE-READY"
  qemu "$log" 300 -cdrom "$iso" -drive file="$vm/empty.qcow2",if=virtio &
  local pid=$!
  for _ in $(seq 300); do grep -q "DMON-LIVE-READY" "$log" 2>/dev/null && break; sleep 1; done
  pkill -P $pid qemu-system-x86_64 2>/dev/null || true; wait $pid 2>/dev/null || true
  grep -q "DMON-LIVE-READY" "$log" && { say "PASS iso boot ($log)"; return 0; }
  die "FAIL iso boot ($log)"
}

install_test() {
  local iso=$1 fixture=$2 plan=$3 log="$res/install-$(basename "$fixture" .qcow2)-$(date +%s).log"
  [[ -f $vm/$fixture ]] || die "fixture $fixture missing (test-vm.sh fixtures)"
  local disk="$vm/run-$fixture"; cp "$vm/$fixture" "$disk"
  # the plan disk: a FAT image labelled DMONTEST (mkfs.fat works on files without root)
  local cfg="$vm/dmontest.img"; rm -f "$cfg"; truncate -s 16M "$cfg"; mkfs.fat -n DMONTEST "$cfg" >/dev/null
  command -v mcopy >/dev/null || die "mtools needed to fill the plan disk (sudo pacman -S mtools)"
  mcopy -i "$cfg" "$plan" ::plan.json
  mcopy -i "$cfg" "${plan%.json}.secrets.json" ::secrets.json
  say "installing to $fixture with $(basename "$plan")"
  qemu "$log" 3600 -cdrom "$iso" -drive file="$disk",if=virtio -drive file="$cfg",format=raw,if=virtio
  expect="$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1])).get("expect","ok"))' "$plan")"
  if [[ $expect == fail ]]; then
    grep -q "DMON-TEST INSTALL-FAIL" "$log" && { say "PASS refused as expected ($log)"; return 0; }
    die "FAIL: installation should have been refused ($log)"
  fi
  grep -q "DMON-TEST INSTALL-OK" "$log" || die "FAIL install ($log)"
  say "booting the installed disk without the ISO"
  local blog="${log%.log}-firstboot.log"
  [[ $fixture == external.qcow2 ]] && note "portable: fresh firmware variables, internal disk detached"
  qemu "$blog" 300 -drive file="$disk",if=virtio &
  local pid=$!
  for _ in $(seq 300); do grep -q "login:" "$blog" 2>/dev/null && break; sleep 1; done
  pkill -P $pid qemu-system-x86_64 2>/dev/null || true; wait $pid 2>/dev/null || true
  grep -q "login:" "$blog" && { say "PASS install + first boot ($blog)"; return 0; }
  die "FAIL first boot ($blog)"
}

case "${1:-}" in
  fixtures) fixtures ;;
  boot) boot_iso "${2:?ISO}" ;;
  install) install_test "${2:?ISO}" "${3:?fixture}" "${4:?plan.json}" ;;
  all)
    iso="${2:?ISO built with DMON_TEST_HOOKS=1}"
    fixtures; boot_iso "$iso"
    for p in "$DMON_ROOT"/linux/tests/vm-plans/*.json; do
      [[ $p == *.secrets.json ]] && continue
      install_test "$iso" "$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["fixture"])' "$p")" "$p"
    done
    date -Is > "$res/vm-passed"; say "all VM tests passed" ;;
  *) die "usage: test-vm.sh fixtures | boot ISO | install ISO FIXTURE PLAN | all ISO" ;;
esac

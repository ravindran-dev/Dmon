#!/usr/bin/env bash
# Boot Dmon and test the installer against disposable QEMU disks.
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"
vm="$DMON_OUT/vm"; res="$DMON_OUT/test-results"
mkdir -p "$vm" "$res"
ovmf_code=/usr/share/edk2/x64/OVMF_CODE.4m.fd
ovmf_vars=/usr/share/edk2/x64/OVMF_VARS.4m.fd
[[ -f $ovmf_code && -f $ovmf_vars ]] || die "OVMF firmware is required (edk2-ovmf)"
accel=(-machine q35)
[[ ! -w /dev/kvm ]] || accel=(-machine "q35,accel=kvm" -cpu host)
boot_timeout=${DMON_VM_BOOT_TIMEOUT:-480}

guest=
stop_guest() {
  if [[ -n $guest ]]; then
    kill "$guest" 2>/dev/null || true
    wait "$guest" 2>/dev/null || true
    guest=
  fi
}
trap stop_guest EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

start_guest() {
  local log=$1 vars=$2 limit=$3 network=$4
  shift 4
  # Keep the network device for firmware enumeration and block external traffic.
  local net=(-nic "user,restrict=on,model=virtio-net-pci")
  [[ $network == offline ]] || net=(-nic "user,model=virtio-net-pci")
  : > "$log"
  timeout "$limit" qemu-system-x86_64 "${accel[@]}" -m "${DMON_VM_RAM:-4096}" -smp "${DMON_VM_CPUS:-4}" \
    -display none -monitor none -no-reboot -serial "file:$log" \
    -drive "if=pflash,format=raw,readonly=on,file=$ovmf_code" -drive "if=pflash,format=raw,file=$vars" \
    "${net[@]}" "$@" >"$log.qemu" 2>&1 &
  guest=$!
}

wait_marker() {
  local log=$1 pattern=$2 until=$((SECONDS + $3))
  while (( SECONDS < until )); do
    if grep -Eq -- "$pattern" "$log"; then return 0; fi
    if ! kill -0 "$guest" 2>/dev/null; then break; fi
    sleep 1
  done
  if grep -Eq -- "$pattern" "$log"; then return 0; fi
  tail -n 35 "$log" "$log.qemu" >&2
  die "missing expected serial output ($log)"
}

fixtures() {
  qemu-img create -f qcow2 "$vm/empty.qcow2" 40G >/dev/null
  qemu-img create -f qcow2 "$vm/small.qcow2" 12G >/dev/null
  truncate -s 80G "$vm/windows.raw"
  sfdisk -q "$vm/windows.raw" <<'TABLE'
label: gpt
size=260MiB, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI system partition"
size=16MiB, type=E3C9E316-0B5C-4DB8-817D-F92DF00215AE, name="Microsoft reserved"
size=40GiB, type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7, name="Basic data"
size=600MiB, type=DE94BBA4-06D1-4D40-A16A-BFD50179D6AC, name="Recovery"
TABLE
  local part_info esp_start data_offset
  part_info=$(sfdisk --json "$vm/windows.raw")
  esp_start=$(python3 -Ic 'import json,sys; print(json.load(sys.stdin)["partitiontable"]["partitions"][0]["start"])' <<< "$part_info")
  data_offset=$(python3 -Ic 'import json,sys; p=json.load(sys.stdin)["partitiontable"]; print(p["partitions"][2]["start"] * p["sectorsize"])' <<< "$part_info")
  mkfs.fat -F 32 -s 1 -n WIN-EFI --offset="$esp_start" "$vm/windows.raw" "$((260 * 1024))" >/dev/null
  printf '%s\n' "$data_offset" > "$vm/windows-data-offset"
  qemu-img convert -f raw -O qcow2 "$vm/windows.raw" "$vm/windows.qcow2"
  qemu-io -f qcow2 -c "write -P 0xa5 $data_offset 65536" "$vm/windows.qcow2" >/dev/null
  rm -f "$vm/windows.raw"
  qemu-img create -f qcow2 "$vm/external.qcow2" 40G >/dev/null
  say "created disposable fixtures in $vm"
}

check_iso() {
  [[ -f $1 && $1 == *.iso ]] || die "ISO file does not exist: $1"
}

check_release_payload() {
  local iso=$1 offset path
  offset=$(iso_root_offset "$iso") || die "the ISO does not contain a readable Dmon root filesystem"
  local fs=(unsquashfs -processors 1 -offset "$offset" -cat "$iso")
  "${fs[@]}" etc/dmon/live >/dev/null || die "the root filesystem lacks the Dmon live marker"
  for path in etc/dmon/test-hooks usr/local/bin/dmon-test-hook etc/systemd/system/dmon-test-hook.service; do
    if "${fs[@]}" "$path" >/dev/null 2>&1; then
      die "release ISO contains the unattended test hook: $path"
    fi
  done
}

boot_iso() {
  local iso=$1 log vars
  check_iso "$iso"
  log="$res/$(basename "$iso" .iso)-boot-$(date +%s).log"
  [[ $iso == *-test.iso ]] || check_release_payload "$iso"
  vars=$(mktemp "$vm/boot-vars.XXXXXXXX")
  cp "$ovmf_vars" "$vars"
  say "booting $iso in UEFI"
  start_guest "$log" "$vars" "$boot_timeout" offline -boot order=d -cdrom "$iso"
  wait_marker "$log" 'DMON-LIVE-READY mode=installer' "$boot_timeout"
  stop_guest
  rm -f "$vars"
  if [[ $iso != *-test.iso ]]; then
    sha256sum -- "$(realpath "$iso")" > "$res/$(basename "$iso").boot-passed"
  fi
  say "PASS live ISO boot ($log)"
}

install_test() {
  local iso=$1 fixture=$2 plan=$3 name out disk cfg vars expect network
  check_iso "$iso"
  [[ $iso == *-test.iso ]] || die "installer tests require a separately named -test.iso"
  [[ -f $vm/$fixture && -f $plan ]] || die "missing test plan or fixture"
  name=$(basename "$plan" .json)
  out="$res/$name"
  disk="$vm/$name.qcow2"
  cfg="$vm/$name.img"
  vars="$vm/$name-vars.fd"
  cp --reflink=auto --sparse=always "$vm/$fixture" "$disk"
  cp "$ovmf_vars" "$vars"
  truncate -s 16M "$cfg"
  mkfs.fat -n DMONTEST "$cfg" >/dev/null
  mcopy -o -i "$cfg" "$plan" ::plan.json
  mcopy -o -i "$cfg" "${plan%.json}.secrets.json" ::secrets.json
  expect=$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1])).get("expect","ok"))' "$plan")
  network=online
  [[ $iso != *-full-test.iso ]] || network=offline
  local target=(-device "virtio-blk-pci,drive=target,serial=DMON-VM-TARGET")
  if [[ $fixture == external.qcow2 ]]; then
    target=(-device qemu-xhci -device "usb-storage,drive=target,serial=DMON-VM-TARGET,removable=on")
  fi
  local install_timeout=${DMON_VM_INSTALL_TIMEOUT:-2400}
  say "installing $name with networking $network"
  start_guest "$out.install.log" "$vars" "$install_timeout" "$network" -boot order=d -cdrom "$iso" \
    -drive "if=none,id=target,format=qcow2,cache=unsafe,file=$disk" "${target[@]}" \
    -drive "if=virtio,format=raw,readonly=on,file=$cfg"
  wait_marker "$out.install.log" 'DMON-TEST (INSTALL-OK|INSTALL-FAIL|HARNESS-FAIL)' "$install_timeout"
  if ! wait "$guest"; then die "VM did not shut down cleanly ($out.install.log)"; fi
  guest=
  if [[ $expect == fail ]]; then
    grep -q 'DMON-TEST INSTALL-FAIL' "$out.install.log" &&
      grep -Eiq 'too small|not enough|needs .*GiB|smaller than' "$out.install.log" ||
      die "installer did not reject the undersized disk as expected ($out.install.log)"
    qemu-img compare "$vm/$fixture" "$disk" >/dev/null ||
      die "the rejected install wrote to its target"
    say "PASS smaller disk rejected without writing ($out.install.log)"
    return
  fi
  if ! grep -q 'DMON-TEST INSTALL-OK' "$out.install.log"; then
    tail -n 40 "$out.install.log" >&2
    die "installation failed ($out.install.log)"
  fi
  if [[ $fixture == windows.qcow2 ]]; then
    qemu-io -r -f qcow2 -c "read -P 0xa5 $(<"$vm/windows-data-offset") 65536" "$disk" >/dev/null ||
      die "Windows data marker changed during installation"
  fi
  say "booting $name from its installed disk with no ISO attached"
  local args=(-drive "if=virtio,format=qcow2,file=$disk")
  if [[ $fixture == external.qcow2 ]]; then
    cp "$ovmf_vars" "$vars"
    args=(-drive "if=none,id=target,format=qcow2,file=$disk" "${target[@]}")
  fi
  start_guest "$out.firstboot.log" "$vars" "$boot_timeout" offline "${args[@]}"
  wait_marker "$out.firstboot.log" 'dmonvm login:' "$boot_timeout"
  stop_guest
  say "PASS $name installed and booted ($out.firstboot.log)"
}

case "${1:-}" in
  fixtures) fixtures ;;
  boot) boot_iso "${2:?ISO}" ;;
  install) install_test "${2:?test ISO}" "${3:?fixture}" "${4:?plan.json}" ;;
  all)
    iso="${2:?ISO built with DMON_TEST_HOOKS=1}"
    rm -f "$res/vm-passed"
    fixtures
    boot_iso "$iso"
    for plan in "$DMON_ROOT"/linux/tests/vm-plans/*.json; do
      [[ $plan == *.secrets.json ]] && continue
      install_test "$iso" "$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["fixture"])' "$plan")" "$plan"
    done
    repo="$DMON_OUT/repo/$DMON_CHANNEL/$ARCH"
    [[ -f $repo/manifest.json ]] || die "missing tested repository manifest: $repo"
    sha256sum -- "$(realpath "$iso")" "$repo/manifest.json" "$repo/dmon.db.tar.zst" \
      "$repo"/*.pkg.tar.zst "$repo"/*.pkg.tar.zst.sig > "$res/vm-passed"
    say "all VM tests passed" ;;
  *) die "usage: test-vm.sh fixtures | boot ISO | install TEST_ISO FIXTURE PLAN | all TEST_ISO" ;;
esac

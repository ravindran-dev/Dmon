"""Dmon Installer tests. Destructive operations run ONLY against sparse disk
image files in a temporary directory; no block device is ever opened for
writing (spec section 14/36).

    python3 -m unittest discover -s linux/tests
"""
from __future__ import annotations

import hashlib
import json
import logging
import os
import pickle
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "installer"))

from dmon_installer import executor, hardware, packages, storage, targetconf  # noqa: E402
from dmon_installer.model import (GPT_ESP, GPT_ROOT_X86_64, GiB, MiB, InstallPlan, ManualAssignment,  # noqa: E402
                                  Secrets, UserAccount)

HAVE_SFDISK = shutil.which("sfdisk") is not None
WINDOWS_LAYOUT = """label: gpt
size=100MiB, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI system partition"
size=16MiB, type=E3C9E316-0B5C-4DB8-817D-F92DF00215AE, name="Microsoft reserved"
size=40GiB, type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7, name="Basic data"
size=600MiB, type=DE94BBA4-06D1-4D40-A16A-BFD50179D6AC, name="Recovery"
"""


def make_image(directory: Path, name: str, size: str, layout: str | None = None) -> Path:
    path = directory / name
    subprocess.run(["truncate", "-s", size, str(path)], check=True)
    if layout:
        subprocess.run(["sfdisk", "-q", str(path)], input=layout, text=True, check=True)
    return path


def hw(firmware: str = "uefi") -> hardware.Hardware:
    return hardware.Hardware(firmware=firmware, efi_bits=64, cpu_vendor="amd", gpus=[{"vendor": "amd", "id": "x"}],
                             memory=8 * GiB)


def plan_for(disk, **kw) -> InstallPlan:
    p = InstallPlan(disk=disk.path, disk_identity=disk.identity(), hostname="dmontest",
                    user=UserAccount("alex", "Alex", True), **kw)
    return p


@unittest.skipUnless(HAVE_SFDISK, "sfdisk required")
class StoragePlanning(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="dmon-installer-test-"))

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def test_empty_disk_clean_uefi(self):
        d = hardware.read_image(make_image(self.tmp, "empty.img", "64G"))
        sp = storage.plan_storage(plan_for(d, storage_mode="clean"), d, "uefi")
        self.assertTrue(sp.ok, sp.errors)
        self.assertTrue(sp.new_table)
        self.assertEqual([o.role for o in sp.creates()], ["esp", "root"])
        self.assertEqual(sp.esp_mount, "/boot")
        self.assertEqual(sp.by_role("esp").size * 512, 1 * GiB)
        self.assertEqual(sp.by_role("root").type, GPT_ROOT_X86_64)

    def test_clean_bios_encrypted_gets_bios_grub_and_boot(self):
        d = hardware.read_image(make_image(self.tmp, "empty.img", "64G"))
        sp = storage.plan_storage(plan_for(d, storage_mode="clean", encrypt=True), d, "bios")
        self.assertTrue(sp.ok, sp.errors)
        self.assertEqual([o.role for o in sp.creates()], ["bios_grub", "boot", "root"])
        self.assertTrue(sp.bios_install and not sp.uefi_install)

    def test_free_space_preserves_windows_and_reuses_esp(self):
        d = hardware.read_image(make_image(self.tmp, "win.img", "80G", WINDOWS_LAYOUT))
        region = d.free[-1]
        sp = storage.plan_storage(plan_for(d, storage_mode="free", free_region_start=region.start), d, "uefi")
        self.assertTrue(sp.ok, sp.errors)
        self.assertFalse(sp.new_table)
        kept = [o for o in sp.ops if o.action == "keep"]
        self.assertEqual(len(kept), 4)
        self.assertFalse(any(o.action == "format" for o in sp.ops))
        for o in sp.creates():
            self.assertGreaterEqual(o.start, region.start)
            self.assertLessEqual(o.start + o.size, region.end)
        self.assertEqual(sp.esp_mount, "/boot/efi")
        self.assertNotIn("label:", sp.sfdisk_script())

    def test_free_space_encrypted_adds_separate_boot(self):
        d = hardware.read_image(make_image(self.tmp, "win.img", "80G", WINDOWS_LAYOUT))
        sp = storage.plan_storage(plan_for(d, storage_mode="free", encrypt=True,
                                           free_region_start=d.free[-1].start), d, "uefi")
        self.assertTrue(sp.ok, sp.errors)
        self.assertEqual([o.role for o in sp.creates()], ["boot", "root"])
        self.assertTrue(sp.by_role("root").encrypt and not sp.by_role("boot").encrypt)

    def test_free_space_insufficient_refuses_without_changes(self):
        d = hardware.read_image(make_image(self.tmp, "small.img", "30G",
                                           "label: gpt\nsize=512MiB, type=U\nsize=20GiB, type=L\n"))
        sp = storage.plan_storage(plan_for(d, storage_mode="free", free_region_start=d.free[-1].start), d, "uefi")
        self.assertFalse(sp.ok)
        self.assertTrue(any("Nothing has been changed" in e for e in sp.errors))
        self.assertEqual(sp.creates(), [])

    def test_free_space_requires_explicit_region(self):
        d = hardware.read_image(make_image(self.tmp, "win.img", "80G", WINDOWS_LAYOUT))
        sp = storage.plan_storage(plan_for(d, storage_mode="free", free_region_start=12345), d, "uefi")
        self.assertFalse(sp.ok)

    def test_free_space_refuses_mbr_and_bios(self):
        d = hardware.read_image(make_image(self.tmp, "mbr.img", "64G", "label: dos\nsize=10GiB, type=83\n"))
        sp = storage.plan_storage(plan_for(d, storage_mode="free", free_region_start=d.free[-1].start), d, "uefi")
        self.assertTrue(any("GPT" in e for e in sp.errors))
        d2 = hardware.read_image(make_image(self.tmp, "win.img", "80G", WINDOWS_LAYOUT))
        sp2 = storage.plan_storage(plan_for(d2, storage_mode="free", free_region_start=d2.free[-1].start), d2, "bios")
        self.assertTrue(any("UEFI" in e for e in sp2.errors))

    def test_portable_has_own_esp_and_removable_boot(self):
        d = hardware.read_image(make_image(self.tmp, "usb.img", "64G"))
        d.transport = "usb"
        sp = storage.plan_storage(plan_for(d, storage_mode="portable"), d, "uefi")
        self.assertTrue(sp.ok, sp.errors)
        self.assertTrue(sp.removable and sp.uefi_install and sp.bios_install)
        self.assertEqual([o.role for o in sp.creates()], ["bios_grub", "esp", "root"])
        self.assertEqual(sp.warnings, [])

    def test_live_medium_and_mounted_disks_are_refused(self):
        d = hardware.read_image(make_image(self.tmp, "live.img", "64G"))
        d.live_medium = True
        self.assertTrue(any("live" in e for e in storage.plan_storage(
            plan_for(d, storage_mode="clean"), d, "uefi").errors))
        d2 = hardware.read_image(make_image(self.tmp, "win.img", "80G", WINDOWS_LAYOUT))
        d2.partitions[2].mountpoints = ["/mnt/windows"]
        self.assertTrue(any("mounted" in e for e in storage.plan_storage(
            plan_for(d2, storage_mode="free", free_region_start=d2.free[-1].start), d2, "uefi").errors))

    def test_too_small_disk(self):
        d = hardware.read_image(make_image(self.tmp, "tiny.img", "8G"))
        self.assertFalse(storage.plan_storage(plan_for(d, storage_mode="clean"), d, "uefi").ok)

    def test_plan_disk_mismatch(self):
        d = hardware.read_image(make_image(self.tmp, "a.img", "64G"))
        p = plan_for(d, storage_mode="clean")
        p.disk = "/dev/other"
        self.assertFalse(storage.plan_storage(p, d, "uefi").ok)

    def test_btrfs_layout(self):
        d = hardware.read_image(make_image(self.tmp, "a.img", "64G"))
        sp = storage.plan_storage(plan_for(d, storage_mode="clean", filesystem="btrfs"), d, "uefi")
        self.assertEqual([s for s, _ in sp.btrfs_subvols], ["@", "@home", "@snapshots", "@log", "@cache"])
        sp2 = storage.plan_storage(plan_for(d, storage_mode="clean", filesystem="btrfs", swap="file",
                                            swap_file_gib=4, separate_home_gib=10), d, "uefi")
        names = [s for s, _ in sp2.btrfs_subvols]
        self.assertNotIn("@home", names)
        self.assertIn("@swap", names)
        self.assertEqual([o.role for o in sp2.creates()], ["esp", "root", "home"])

    def test_manual_validation(self):
        d = hardware.read_image(make_image(self.tmp, "win.img", "80G", WINDOWS_LAYOUT))
        esp = d.partitions[0].path
        region = d.free[-1]
        ok_plan = plan_for(d, storage_mode="manual", manual=[
            ManualAssignment("/boot/efi", "vfat", False, esp),
            ManualAssignment("/", "ext4", True, "", region.start, 30 * GiB // 512)])
        sp = storage.plan_storage(ok_plan, d, "uefi")
        self.assertTrue(sp.ok, sp.errors)
        self.assertEqual(sp.esp_mount, "/boot/efi")
        bad = plan_for(d, storage_mode="manual", manual=[
            ManualAssignment("/", "ext4", True, "", region.start, 30 * GiB // 512),
            ManualAssignment("/home", "ext4", True, "", region.start + 2048, 2 * GiB // 512),
            ManualAssignment("/data", "ext4", True, d.partitions[2].path)])
        errs = " ".join(storage.plan_storage(bad, d, "uefi").errors)
        self.assertIn("overlap", errs)
        self.assertIn("EFI system partition", errs)
        no_root = plan_for(d, storage_mode="manual", manual=[ManualAssignment("/boot/efi", "vfat", False, esp)])
        self.assertIn("assign a partition to /", " ".join(storage.plan_storage(no_root, d, "uefi").errors))
        enc_no_boot = plan_for(d, storage_mode="manual", manual=[
            ManualAssignment("/boot/efi", "vfat", False, esp),
            ManualAssignment("/", "ext4", True, "", region.start, 30 * GiB // 512, True)])
        self.assertIn("unencrypted /boot", " ".join(storage.plan_storage(enc_no_boot, d, "uefi").errors))
        traversal = plan_for(d, storage_mode="manual", manual=[ManualAssignment("/../etc", "ext4", True, "",
                                                                                region.start, GiB // 512)])
        self.assertIn("invalid mount point", " ".join(storage.plan_storage(traversal, d, "uefi").errors))


@unittest.skipUnless(HAVE_SFDISK, "sfdisk required")
class RealPartitioningOnImages(unittest.TestCase):
    """Runs the executor's real partition step against image files."""

    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="dmon-installer-test-"))
        self.logdir = self.tmp / "log"
        executor.LOG_DIR = self.logdir

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def _execute(self, disk, plan, steps=("preflight", "backup_table", "partition")):
        sp = storage.plan_storage(plan, disk, "uefi")
        self.assertTrue(sp.ok, sp.errors)
        ex = executor.Executor(plan, sp, Secrets("pw"), hw(), runner=executor.Runner())
        ex.packages = []
        for name in steps:
            if name == "preflight":
                ex.verify_disk()
            else:
                getattr(ex, name)()
        return sp

    def test_free_space_install_preserves_partitions_and_data(self):
        img = make_image(self.tmp, "win.img", "80G", WINDOWS_LAYOUT)
        before = json.loads(subprocess.check_output(["sfdisk", "-J", str(img)]))["partitiontable"]
        d = hardware.read_image(img)
        p3 = d.partitions[2]
        marker = os.urandom(1 << 20)
        with open(img, "r+b") as fh:            # "Windows data" stand-in
            fh.seek(p3.start * 512)
            fh.write(marker)
        digest = hashlib.sha256(marker).hexdigest()
        self._execute(d, plan_for(d, storage_mode="free", free_region_start=d.free[-1].start))
        after = json.loads(subprocess.check_output(["sfdisk", "-J", str(img)]))["partitiontable"]
        self.assertEqual(after["id"], before["id"])
        self.assertEqual(after["partitions"][:4], before["partitions"])
        self.assertEqual(len(after["partitions"]), 5)          # ESP reused: only the root is new
        with open(img, "rb") as fh:
            fh.seek(p3.start * 512)
            self.assertEqual(hashlib.sha256(fh.read(1 << 20)).hexdigest(), digest)
        backups = list(self.logdir.glob("ptable-win.img-*.sfdisk"))
        self.assertEqual(len(backups), 1)
        self.assertIn("Basic data", backups[0].read_text())

    def test_clean_install_writes_new_gpt(self):
        img = make_image(self.tmp, "disk.img", "64G", WINDOWS_LAYOUT)
        d = hardware.read_image(img)
        self._execute(d, plan_for(d, storage_mode="clean"))
        after = json.loads(subprocess.check_output(["sfdisk", "-J", str(img)]))["partitiontable"]
        self.assertEqual([p["type"] for p in after["partitions"]], [GPT_ESP, GPT_ROOT_X86_64])

    def test_changed_table_aborts_before_writing(self):
        img = make_image(self.tmp, "win.img", "80G", WINDOWS_LAYOUT)
        d = hardware.read_image(img)
        plan = plan_for(d, storage_mode="free", free_region_start=d.free[-1].start)
        # someone repartitions the disk after the review
        subprocess.run(["sfdisk", "-q", "--append", str(img)], input="size=1GiB, type=L\n", text=True, check=True)
        table = subprocess.check_output(["sfdisk", "-d", str(img)])
        with self.assertRaises(executor.InstallError):
            self._execute(d, plan)
        self.assertEqual(subprocess.check_output(["sfdisk", "-d", str(img)]), table)

    def test_identity_mismatch_aborts(self):
        img = make_image(self.tmp, "a.img", "64G")
        d = hardware.read_image(img)
        plan = plan_for(d, storage_mode="clean")
        plan.disk_identity = {**plan.disk_identity, "serial": "someone-else"}
        with self.assertRaises(executor.InstallError):
            self._execute(d, plan)

    def test_real_disks_refused_outside_live_environment(self):
        d = hardware.read_image(make_image(self.tmp, "a.img", "64G"))
        plan = plan_for(d, storage_mode="clean")
        sp = storage.plan_storage(plan, d, "uefi")
        sp.disk.is_image = False                  # pretend it is a real disk
        ex = executor.Executor(plan, sp, Secrets("pw"), hw(), runner=executor.Runner())
        if not executor.in_live_environment():
            with self.assertRaisesRegex(executor.InstallError, "live environment"):
                ex.preflight()

    def test_package_failure_happens_before_partitioning_or_cleanup(self):
        disk = hardware.read_image(make_image(self.tmp, "empty.img", "64G"))
        plan = plan_for(disk, storage_mode="clean")
        sp = storage.plan_storage(plan, disk, "uefi")
        runner = Mock()
        ex = executor.Executor(plan, sp, Secrets("pw"), hw(), runner=runner)
        ex.preflight = Mock()
        ex.check_packages = Mock(side_effect=executor.InstallError("offline package is missing"))
        with self.assertRaisesRegex(executor.InstallError, "offline package"):
            ex.run()
        runner.run.assert_not_called()

    def test_cleanup_only_unmounts_resources_the_installer_opened(self):
        disk = hardware.read_image(make_image(self.tmp, "empty.img", "64G"))
        plan = plan_for(disk, storage_mode="clean")
        sp = storage.plan_storage(plan, disk, "uefi")
        runner = Mock()
        ex = executor.Executor(plan, sp, Secrets("pw"), hw(), runner=runner, target=self.tmp / "target")
        ex.active_swaps = ["/dev/dmon-test-swap"]
        ex.mounted_target = True
        ex.unmount()
        ex.unmount()
        self.assertEqual([item.args[0] for item in runner.run.call_args_list],
                         [["swapoff", "/dev/dmon-test-swap"], ["umount", "-R", str(ex.t)]])

    def test_final_validation_resets_machine_id_created_by_package_hooks(self):
        disk = hardware.read_image(make_image(self.tmp, "empty.img", "64G"))
        plan = plan_for(disk, storage_mode="clean")
        sp = storage.plan_storage(plan, disk, "uefi")
        ex = executor.Executor(plan, sp, Secrets("pw"), hw(), target=self.tmp / "target")
        machine_id = ex.t / "etc/machine-id"
        machine_id.parent.mkdir(parents=True)
        machine_id.write_text("a" * 32 + "\n")

        def check_machine_id(*_):
            self.assertEqual(machine_id.read_text(), "")
            return []

        with patch.object(executor.validate, "check", side_effect=check_machine_id):
            ex.check_target()


class PlanAndSecrets(unittest.TestCase):
    def test_plan_roundtrip_has_no_secrets(self):
        p = InstallPlan(user=UserAccount("alex"), manual=[ManualAssignment("/", "ext4", True, "/dev/x1")])
        q = InstallPlan.from_json(p.to_json())
        self.assertEqual(q, p)
        flat = json.loads(p.to_json())
        self.assertIsInstance(flat["root_password"], bool)   # a flag, never a value
        with self.assertRaises(ValueError):
            InstallPlan.from_json(json.dumps({**json.loads(p.to_json()), "passphrase": "x"}))
        with self.assertRaises(ValueError):
            InstallPlan.from_json(json.dumps({**json.loads(p.to_json()), "plan_version": 9}))

    def test_secrets_never_serialise(self):
        s = Secrets("userpw", "rootpw", "lukspw")
        self.assertNotIn("userpw", repr(s) + str(s))
        with self.assertRaises(TypeError):
            pickle.dumps(s)

    def test_redactor(self):
        s = Secrets("hunter2", "", "correct horse")
        rec = logging.LogRecord("x", logging.INFO, "f", 1, "pw=%s luks=%s", ("hunter2", "correct horse"), None)
        executor.Redactor(s).filter(rec)
        self.assertNotIn("hunter2", rec.getMessage())
        self.assertNotIn("correct horse", rec.getMessage())

    def test_runner_never_logs_stdin(self):
        with self.assertLogs("dmon-installer", level="INFO") as cm:
            executor.Runner(dry_run=True).run(["cryptsetup", "open", "--key-file=-", "/dev/x"], input="topsecret")
        self.assertNotIn("topsecret", "\n".join(cm.output))


class TargetConfig(unittest.TestCase):
    def test_identity_validation(self):
        good = InstallPlan(hostname="dmon-pc", user=UserAccount("alex"), timezone="Asia/Kolkata")
        self.assertEqual(targetconf.validate_identity(good), [])
        bad = InstallPlan(hostname="-Bad_", user=UserAccount("root", "a:b"), timezone="../../etc/passwd")
        self.assertEqual(len(targetconf.validate_identity(bad)), 4)

    def test_mkinitcpio(self):
        self.assertIn("sd-encrypt", targetconf.mkinitcpio_dropin(True, False))
        self.assertNotIn("sd-encrypt", targetconf.mkinitcpio_dropin(False, False))
        hooks = lambda t: next(ln for ln in t.splitlines() if ln.startswith("HOOKS"))  # noqa: E731
        self.assertNotIn("autodetect", hooks(targetconf.mkinitcpio_dropin(False, True)))
        self.assertIn("autodetect", hooks(targetconf.mkinitcpio_dropin(False, False)))
        self.assertIn("plymouth", targetconf.mkinitcpio_dropin(False, False))

    def test_cmdline_and_grub(self):
        c = targetconf.kernel_cmdline(luks=[("1234", "cryptroot")], btrfs=True, nvidia=False)
        self.assertEqual(c, "rd.luks.name=1234=cryptroot root=/dev/mapper/cryptroot rootflags=subvol=@")
        text = targetconf.edit_default_grub('GRUB_TIMEOUT=5\n#GRUB_THEME="/x"\nOTHER=1\n',
                                            targetconf.grub_settings(c, False, "/boot/grub/themes/t/theme.txt"))
        self.assertIn('GRUB_THEME="/boot/grub/themes/t/theme.txt"', text)
        self.assertIn("OTHER=1", text)
        self.assertEqual(text.count("GRUB_TIMEOUT="), 1)

    def test_pacman_sections(self):
        base = "[options]\nX=1\n\n[core]\nInclude = a\n\n#[multilib]\n#Include = /etc/pacman.d/mirrorlist\n"
        out = targetconf.pacman_dmon_section(base)
        self.assertLess(out.index("[dmon]"), out.index("[core]"))
        self.assertEqual(targetconf.pacman_dmon_section(out), out)
        self.assertIn("\n[multilib]\nInclude = /etc/pacman.d/mirrorlist", targetconf.pacman_enable_multilib(base))
        self.assertFalse(targetconf.mirrorlist_has_server("# Server = x\n"))

    def test_locale_gen(self):
        out = targetconf.locale_gen("#en_US.UTF-8 UTF-8\n#de_DE.UTF-8 UTF-8\n", ["en_US.UTF-8"])
        self.assertIn("\nen_US.UTF-8 UTF-8".lstrip(), out.splitlines())
        self.assertIn("#de_DE.UTF-8 UTF-8", out)


class PackageSelection(unittest.TestCase):
    def test_profiles_and_drivers(self):
        p = InstallPlan(profile="standard", filesystem="btrfs", encrypt=True)
        pk = packages.select(p, cpu_vendor="intel", gpu_vendors=["intel", "nvidia"], firmware="uefi",
                             bluetooth=False, laptop=True)
        for want in ("dmon-desktop", "swayfx", "intel-ucode", "btrfs-progs", "cryptsetup", "vulkan-intel"):
            self.assertIn(want, pk)
        self.assertFalse(any(x.startswith("nvidia") for x in pk), "never install NVIDIA unless chosen")
        self.assertEqual(len(pk), len(set(pk)))
        p.gpu_driver, p.kernel = "nvidia-open", "linux-lts"
        pk2 = packages.select(p, cpu_vendor="intel", gpu_vendors=["nvidia"], firmware="uefi",
                              bluetooth=False, laptop=False)
        self.assertIn("nvidia-open-dkms", pk2)
        self.assertIn("linux-lts-headers", pk2)

    def test_rejects_unoffered_packages(self):
        with self.assertRaises(ValueError):
            packages.select(InstallPlan(extra_packages=["yay"]), cpu_vendor="amd", gpu_vendors=[],
                            firmware="uefi", bluetooth=False, laptop=False)
        self.assertTrue(packages.needs_multilib(packages.PROFILE_PACKAGES["gaming"]))


class FreeRegions(unittest.TestCase):
    def test_alignment_and_minimum(self):
        from dmon_installer.model import Partition
        parts = [Partition("p1", 1, 2048, 204800, GPT_ESP), Partition("p2", 2, 206849, 1000, "L")]
        regions = hardware.free_regions(34, 10_000_000, parts, 512)
        for r in regions:
            self.assertEqual(r.start % 2048, 0)
            self.assertGreaterEqual(r.size, 2048)
        self.assertEqual(regions[-1].start, 208896)


if __name__ == "__main__":
    unittest.main()


@unittest.skipUnless(HAVE_SFDISK, "sfdisk required")
class VMPlans(unittest.TestCase):
    """The VM test plans must be valid against fixtures shaped like test-vm.sh's."""
    LAYOUTS = {"windows.qcow2": ("80G", WINDOWS_LAYOUT.replace("size=100MiB", "size=260MiB")),
               "empty.qcow2": ("40G", None), "external.qcow2": ("40G", None), "small.qcow2": ("12G", None)}

    def test_vm_plans_match_fixtures(self):
        plans = sorted((ROOT / "tests/vm-plans").glob("*.json"))
        plans = [p for p in plans if not p.name.endswith(".secrets.json")]
        self.assertGreaterEqual(len(plans), 5)
        with tempfile.TemporaryDirectory() as tmp:
            for path in plans:
                raw = json.loads(path.read_text())
                expect = raw.pop("expect", "ok")
                fixture = raw.pop("fixture")
                self.assertTrue(raw.pop("dmon_test"))
                plan = InstallPlan.from_json(json.dumps(raw))
                size, layout = self.LAYOUTS[fixture]
                disk = hardware.read_image(make_image(Path(tmp), path.stem + ".img", size, layout))
                disk.path = plan.disk                       # /dev/vda inside the VM
                self.assertEqual(disk.size, plan.disk_identity["size"], path.name)
                sp = storage.plan_storage(plan, disk, "uefi")
                self.assertEqual(sp.ok, expect == "ok", f"{path.name}: {sp.errors}")
                self.assertEqual(targetconf.validate_identity(plan), [], path.name)

"""Dmon Installer - guided installation backend shared by every frontend.

Layers (spec section 11):
  hardware   discovery (read-only: lsblk, sfdisk -J, /sys, /proc)
  model      dataclasses: disks, the declarative InstallPlan, Secrets
  storage    planning + validation of the four storage modes (pure)
  packages   profile / kernel / driver package selection (pure)
  targetconf file contents for the target system (pure)
  executor   performs a validated plan against an explicit target
  validate   checks the installed target
  tui        terminal frontend
"""
VERSION = "0.2.0"

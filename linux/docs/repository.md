# The Dmon repository

Dmon packages are published in a signed pacman repository with two channels:
`staging` (new builds) and `stable` (promoted after VM tests pass).

    [dmon]
    SigLevel = Required
    Include = /etc/pacman.d/dmon-mirrorlist

`dmon-keyring` installs the signing key and `pacman-key --populate dmon`
trusts it; `dmon-mirrorlist` provides the servers.

## Dmon Desktop on an existing Arch Linux

    # 1. trust the key (verify the fingerprint against the release notes)
    sudo pacman-key --recv-keys <FINGERPRINT> && sudo pacman-key --lsign-key <FINGERPRINT>
    # 2. add the [dmon] section above (Server = <repository URL>/$repo/$arch)
    sudo pacman -Syu dmon-keyring dmon-mirrorlist
    # 3. install
    sudo pacman -S dmon-desktop          # or dmon-minimal
    sudo systemctl enable sddm            # if no display manager is enabled

Log in with the **Dmon** session. On first login `dmon-seed` copies the
defaults into `~/.config` without overwriting anything you already have.

Installing the desktop on Arch does **not** change `/etc/os-release`: only
`dmon-branding` (part of `dmon-base`, i.e. Dmon Linux proper) does.

## Package list

See [inventory.md](inventory.md#package-map).

## Removal

    dmon uninstall           # explains what is removed and what stays
    sudo pacman -Rns dmon-desktop dmon-shell dmon-core

Your files in `~/.config` are never removed.

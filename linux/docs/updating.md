# Updating

    dmon update          # shows the plan
    dmon update --run    # sudo pacman -Syu, then migrates your Dmon defaults

Equivalent to `sudo pacman -Syu` followed by `dmon-seed` on your next login.
Dmon Linux is rolling: update regularly, read the Arch news
(<https://archlinux.org/news/>) before large updates, and keep a snapshot on
btrfs installs.

If an update breaks booting, use the ISO's **Recovery environment**
([recovery.md](recovery.md)).

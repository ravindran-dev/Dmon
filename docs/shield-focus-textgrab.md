# Shield, Focus mode, Text grab and Hotspot doctor

The other tools are in [Dmon Tools](dmon-tools.md).

| Tool | Shortcut | Also |
|---|---|---|
| Dmon Shield | `Super+Alt+S` | Hub: "Dmon Shield" |
| Focus mode | `Super+Alt+F` | Hub, `dmon-run.sh focus start 25`, `stop`, `add 5` |
| Exam mode | `Super+Alt+E` or the Tools button, then the switch; Hub Settings, "Focus & exam" | `dmon-exam on`, `off`, `log` |
| Text grab | `Super+Alt+T` | Hub: "Text grab" |
| Hotspot doctor | the Tools button, "Hotspot doctor" (`popup.sh tools doctor`) | a notification when the shared internet is weak |

The Tools button on the bar, left of the power button, opens the menu with all of them. Right click
starts Text grab.

Shield's firewall switch and Focus mode's website blocking need two root helpers.
Install them once with `sudo ./shield/install.sh` (also part of `install-root.sh`).
The firewall stays off until you switch it on.

**Firewall.** Its own nftables table, `inet dmon_shield`: incoming connections are
dropped, except for replies, ping, DHCP, device discovery, and names and addresses
for hotspot devices and virtual machines. Outgoing and forwarded traffic is not touched. Ports you allow are kept in
`/etc/dmon/firewall-ports`. Changes ask for your password. By hand:
`sudo systemctl disable --now dmon-firewall.service`.

**Updates.** `checkupdates` compared with Arch's public security tracker. The
tracker does not list every problem, so no match does not mean no risk: Shield
also names pending updates of programs that face the internet.

**Blocked websites.** A copy of `/etc/hosts` with the sites is mounted over the
real file, which is never edited. A systemd timer removes it, and so does a
restart. An open page may keep working for about a minute. A browser that is set
to always use its own DNS over HTTPS can ignore the block.

**Text grab.** Reads with Tesseract (`tesseract-data-eng`, plus any other
`tesseract-data-*` you install). Translation uses a model in the local Ollama;
`DMON_TRANSLATE_MODEL` picks another one. No text leaves the computer.
The Tools menu's Text grab page keeps the last 200 grabs and their translations with the
time, ready to copy, in `~/.local/state/dmon/text-grabs.json` (readable by you only).
"Clear" removes them all.

**Data per phone.** Counted every minute while the hotspot is on, per day and in
total, in `~/.local/share/waybar-hotspot/devices.sqlite3`.

While a focus session runs, a timer next to AI usage on the bar counts down. Left click
opens Focus, right click stops it.

## Updates

"View and update" in Shield opens the update window (`dmon-run.sh update-window`): every
waiting package with its versions and size, security fixes first, Arch news since the last
update and a battery warning. Installing asks for the password once (pkexec) and runs a
full `pacman -Syu`; pacman keeps going when the window is hidden, sleep is held
back, and the window returns when it is done.
If pacman needs an answer, the window offers the terminal instead.
`DMON_UPDATE_TEST='shell commands'` runs those commands in place of pacman.

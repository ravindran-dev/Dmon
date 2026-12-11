# Dmon live medium, root console (tty1 autologin; only reached in recovery mode
# or when the desktop could not start).
[ -f ~/.bashrc ] && . ~/.bashrc
if [ "$(tty)" = /dev/tty1 ] && [ "$(cat /run/dmon/mode 2>/dev/null)" = recovery ]; then
  dmon-recovery
fi
echo "Dmon Linux live medium. Installer: dmon-install   Recovery: dmon-recovery   Desktop: systemctl start sddm"

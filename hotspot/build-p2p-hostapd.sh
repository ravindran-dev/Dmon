#!/usr/bin/env bash
# Build an optional hostapd for a pre-created Wi-Fi Direct group owner.
set -euo pipefail

if (( $# < 1 || $# > 2 || EUID == 0 )); then
  echo "Run as a regular user: bash $0 <output-binary> [source-archive]" >&2
  exit 2
fi

version=2.12
checksum=f43502561c28ba47ab77e18e1a973d07361c68cc8b14178e619bd5796b70eabd
output=$(realpath -m -- "$1")
archive=${2:-}
if [[ -n $archive ]]; then archive=$(realpath -e -- "$archive"); fi
build=$(mktemp -d)
trap 'rm -rf -- "$build"' EXIT
cd "$build"
if [[ -n $archive ]]; then
  cp -- "$archive" hostapd.tar.gz
else
  curl -fsSL --retry 2 --max-time 60 "https://w1.fi/releases/hostapd-$version.tar.gz" -o hostapd.tar.gz
fi
printf '%s  hostapd.tar.gz\n' "$checksum" | sha256sum --check --status
tar -xzf hostapd.tar.gz
cd "hostapd-$version"

# Keep the existing interface type. Intel exposes two-channel concurrency for
# P2P-GO only, while nl80211 hostapd defaults to forcing the ordinary AP type.
driver=src/drivers/driver_nl80211.c
original='\tif \(drv->hostapd \|\| bss->static_ap\)\n\t\tnlmode = NL80211_IFTYPE_AP;'
if [[ $(grep -Pzo -- "$original" "$driver" | tr -cd '\0' | wc -c) != 1 ]]; then
  echo "Hostapd source does not match the expected driver code." >&2
  exit 1
fi
sed -i '/^\tif (drv->hostapd || bss->static_ap)$/{
N
s/.*\n\t\tnlmode = NL80211_IFTYPE_AP;/\tif (drv->hostapd \&\&\
\t    nl80211_get_ifmode(bss) == NL80211_IFTYPE_P2P_GO)\
\t\tnlmode = NL80211_IFTYPE_P2P_GO;\
\telse if (drv->hostapd || bss->static_ap)\
\t\tnlmode = NL80211_IFTYPE_AP;/
}' "$driver"

cd hostapd
cp defconfig .config
printf '\nCONFIG_DEBUG_FILE=y\n' >> .config
make -j"${JOBS:-4}" hostapd
install -m755 hostapd "$output"

#!/bin/sh
# Chrome supplies the extension origin rather than the native host manifest.
exec "$(dirname -- "$0")/dmon-browser-host" dmon_theme

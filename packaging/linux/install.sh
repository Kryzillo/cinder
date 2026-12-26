#!/bin/sh
# Installs Cinder for your user account: app menu entry, icon and start at login. No password needed.
# The background service (tuning at boot, fan control, CPU power) is set up from inside the app.
set -eu
cd "$(dirname "$0")"
# a plain message instead of the loader's "version GLIBC_2.34 not found"
v=$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '{print $2}')
case "$v" in
    2.[0-9] | 2.[12][0-9] | 2.3[0-3])
        echo "Cinder needs a newer Linux: glibc 2.34 or later (this one has $v). Ubuntu 22.04, Debian 12, Fedora 35, RHEL 9 and newer work." >&2
        exit 1 ;;
esac
./cinder --install
echo "If Cinder is already open, quit it first (Ctrl+Q). Then open Cinder from your app menu. You can delete this folder now."

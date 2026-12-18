#!/bin/sh
# Installs Cinder for your user account: app menu entry, icon and start at login. No password needed.
# The background service (tuning at boot, fan control, CPU power) is set up from inside the app.
set -eu
cd "$(dirname "$0")"
./cinder --install
echo "Open Cinder from your app menu. You can delete this folder now."

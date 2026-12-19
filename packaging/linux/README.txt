Cinder - hardware monitor and tuner

Install
  Open "cinder" (double-click it; choose Run if asked) and click Install at the top of the window.
  Or, in a terminal in this folder: ./install.sh
  Cinder is then in your app menu and opens when you log in. Nothing needs a password.
  You can delete this folder afterwards.

  Needs a 64-bit PC with glibc 2.34 or newer: Ubuntu 22.04, Debian 12, Fedora 35, RHEL 9,
  SteamOS 3.5 or newer, or any current rolling distribution.

Background service (optional)
  GPU and CPU tuning, case fan control and CPU power readings need a small background service.
  Cinder offers to set it up and asks for your password once.

Uninstall
  Settings > Troubleshooting > Uninstall, or run: ~/.local/share/cinder/cinder --uninstall

Problems
  Settings > Troubleshooting > Create test report saves a zip to your Desktop. Send it to whoever
  gave you Cinder. Nothing is ever uploaded automatically.
  If Cinder won't open, run: ./cinder --safe-mode
  It stays in safe mode until you choose "Try normal mode" in the banner or in Settings.

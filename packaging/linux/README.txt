Cinder - hardware monitor and tuner

Install
  Double-click install.sh (or run ./install.sh in a terminal), or open "cinder" and click Install.
  Cinder is then in your app menu and opens when you log in. Nothing needs a password.
  You can delete this folder afterwards.

Background service (optional)
  GPU and CPU tuning, case fan control and CPU power readings need a small background service.
  Cinder offers to set it up and asks for your password once.

Uninstall
  Settings > Troubleshooting > Uninstall, or run: ~/.local/share/cinder/cinder --uninstall

Problems
  Settings > Troubleshooting > Create test report saves a zip to your Desktop. Send it to whoever
  gave you Cinder. Nothing is ever uploaded automatically.
  If Cinder won't open, run it once with: ./cinder --safe-mode

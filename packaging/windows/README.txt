Cinder - hardware monitor (portable version)

Run cinder.exe. Nothing is installed; settings are kept in %APPDATA%\Cinder.
If an older Cinder is open, quit it first (Ctrl+Q): otherwise you only get its window again.
The installer (Cinder-...-Setup-x64.exe) adds a Start menu entry and can open Cinder when you sign in.

Windows may warn that the app is from an unknown publisher (it isn't code-signed yet):
click "More info", then "Run anyway".

To remove this copy: if you tuned the graphics card or the processor, open that tab of the Tuning page and click
"Stock settings", then "Apply". In Settings, turn off NVIDIA tuning and "Open at login" if they're on, and remove
the hardware service (Hardware sensors) if you set it up. If you turned on frame rates, run cinder.exe --fps-undo. Then quit
Cinder (Ctrl+Q) and delete this folder. Your settings are in %APPDATA%\Cinder and the logs in %LOCALAPPDATA%\Cinder;
delete those two folders as well if you want everything gone. If the PC crashed while an NVIDIA tune was on, a
small note about it may stay in Program Files\Cinder\NVIDIA; delete that folder too.

Problems: Settings > Troubleshooting > Create test report saves a zip to your Desktop. Attach it to an
issue at https://github.com/Kryzillo/cinder/issues (anyone can read it there). Nothing is ever uploaded automatically.
If Cinder won't open, use "Cinder (safe mode)" in the Start menu (installed version)
or run: cinder.exe --safe-mode
It stays in safe mode until you choose "Try normal mode" in the banner or in Settings.

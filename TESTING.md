# Testing Cinder

Thanks for trying Cinder. It shows what your processor (CPU) and graphics card (GPU) are doing: temperatures,
power, clock speeds, fan speeds and which programs are busy. This is a test version, so some things may be
wrong or missing. The most useful thing you can do is tell me when something looks off.

It takes about 10 minutes.

## 1. Install it

### Windows 10 or 11

1. Download `Cinder-…-Setup-x64.exe`.
2. Double-click it. Windows will probably show a blue box that says **"Windows protected your PC"**. That's
   because the app isn't signed with a paid certificate yet. Click **More info**, then **Run anyway**.
3. Click through the installer. It doesn't need an administrator password.
4. Cinder opens at the end. It's also in the Start menu.

Don't want to install anything? Download `Cinder-…-windows-x64-portable.zip` instead, unzip it and double-click
`cinder.exe`.

### Linux (including SteamOS desktop mode)

1. Download `Cinder-…-linux-x86_64.tar.gz` and extract it (right-click it, then **Extract**).
2. Open the extracted folder and double-click `cinder`. If your file manager asks, choose **Run** or
   **Execute**.
3. Cinder offers to install itself at the top of the window. Click **Install**. It's then in your app menu and
   opens when you log in. No password needed. You can delete the downloaded folder afterwards.

On SteamOS, do this in Desktop Mode.

## 2. Try it

Leave Cinder open while you use your computer normally, then play a game for 10 minutes if you can.
Please check these and note anything strange:

- [ ] **Overview**: does it name your processor and graphics card correctly?
- [ ] Do the temperatures look believable? (Usually 30–50 °C when idle and 60–90 °C in games. On AMD graphics
      cards, **Hotspot** is the hottest point on the chip and reads higher: up to about 100 °C in games.)
- [ ] Does the graphics card's usage and power go up when a game is running?
- [ ] **Processes**: is your game near the top while it's running?
- [ ] **Sensors**: are there readings, and do any show impossible numbers (like -40 °C or 9000 W)?
- [ ] **System**: are your motherboard, memory and drives listed correctly?
- [ ] **Display**: does it name your monitor (or TV) correctly, and how it's plugged in (HDMI, DisplayPort or
      built-in screen)? Is the resolution and refresh rate (Hz) the one you use? With more than one screen, is
      each one there?
- [ ] **Overview → Disk**: are all your drives there, with believable temperatures? (Spinning hard drives show
      none on purpose.)
- [ ] Linux only: Cinder now draws its own window bar. Can you move the window by dragging the top, resize it from
      the edges, and use the minimize, maximize and close buttons at the top right?
- [ ] **Settings**: turn on **Open at login**, restart your computer, and check that Cinder opens.
- [ ] Does Cinder slow anything down or make a game stutter?
- [ ] **Game overlay** lets you show stats on top of games. Does it appear? On Windows (new in Beta 0.19.1): turn on
      **Show the overlay** at the top of the page and set the game to borderless or windowed mode. Does it show over
      the game, in the place and colours you picked? Does Alt+Shift+F9 hide and show it? Does the game still get all
      your clicks and keys? For FPS (new in Beta 0.19.2), click **Allow FPS…** on the page, say yes to Windows, then
      sign out and back in. Does the FPS line match the game's own counter or another tool's?
- [ ] **Network**: does it show your connection (wired or Wi-Fi), your address and your router? Click **Start**
      to run a speed test. Is the result close to your internet plan or another speed test? (It runs for a few
      seconds each way and uses up to about 800 MB on a gigabit connection.)
- [ ] **Settings → Appearance**: try **Light** and **Dark**, and look at a few pages in each. With **System**,
      does Cinder switch when you change your desktop between light and dark?

A temperature only turns red when that part is slowing itself down because it's too hot (thermal throttling).
Point at the (i) next to it to see the likely reasons. If you ever see red, please send a report.

If you have another monitoring app (Task Manager's Performance tab, HWiNFO, MSI Afterburner, or Adrenalin),
compare a few numbers. Different apps disagree a little; a big difference is worth reporting.

**Background service (Linux only).** Cinder may offer to set up a background service for tuning and fan
control. It asks for your password once, in a box that shows a long technical command starting with
`/bin/sh`. That's expected. You don't need the service to test monitoring, so skip it if you're unsure.

**Tuning** changes clock speeds, power limits and fan curves. You don't need to test it.
If you do, change one thing at a time by small amounts. **Stock settings** followed by **Apply** undoes a
tune. If the computer freezes or crashes after a tune, Cinder leaves out the risky settings (clocks and voltage) until you apply them again.

**NVIDIA tuning (alpha, Windows and Linux)** has never run on a real NVIDIA card. It may have bugs, and a bad setting
can crash or freeze your PC. It's off until you turn on **Settings → NVIDIA tuning (alpha)**; then use the Tuning page.
On Windows, after updating Cinder, open Tuning and click **Update NVIDIA tuning…** once, so its background task is the
new version too.
Try a small power-limit change first, then the fan curve, then small clock offsets, and send a test report either way.
Don't use it at the same time as MSI Afterburner or another tuning program.

On Windows, AMD tuning is experimental; so far one tester has tried it, on a Radeon RX 7800 XT. It's off until you
turn on **Settings → AMD graphics tuning**. If you have an AMD card and want to help:
first make a test report (it lists what your card offers, without changing anything). Then try the fan curve or a
small power-limit change, and check that AMD Software's own Tuning page shows the same values. Don't use AMD
Software's tuning and Cinder's at the same time.

**Formatting a drive** (the **Format…** button next to a drive on the **Drives** page) erases everything on that
drive, for good. You don't need to test it. If you want to, only use an empty USB stick you don't need. Plug it
in before you start Cinder (the Drives page lists the drives Cinder found when it started), read the big red
warning, and check that the name and size in the box are that stick's. Never try it on a drive with anything you
want to keep. On Linux you type ERASE and may be asked for your password; on Windows, Windows' own
Format window opens next.

## 3. Send me a test report

Whenever something looks wrong, and once at the end even if everything was fine:

1. Go to **Settings**, then **Troubleshooting**, then click **Report a bug**.
2. Describe what happened and click **Save bug report**. A file called `Cinder-bug-report-….zip` appears on
   your Desktop. (**Create test report**, just below, saves the same thing without a description.)
3. Send me that file however you like.

**What's in it:** your hardware model names, sensor readings, Cinder's settings and logs, and any crash details.

**What's removed:** your user name, your computer's name, your home folder path, email addresses and network
hardware (MAC) addresses are replaced with placeholders before the file is saved. You can open the zip and read
everything in it before sending.

Cinder never sends reports anywhere. A report only leaves your computer if you send it. (If your Desktop is
backed up to OneDrive or another cloud service, that service will copy the report like any other file.)

## If Cinder won't open or crashes

- Open it again. If it failed to start last time, it opens in **safe mode** by itself: it draws the window
  without the graphics card and skips the graphics driver add-ons. A yellow bar at the top says so.
- On Windows you can also start **Cinder (safe mode)** from the Start menu.
- On Linux, open a terminal in the Cinder folder and run `./cinder --safe-mode`.
- If it now works, please still create a test report. It includes details about the crash.
- Click **Try normal mode** in the yellow bar to go back.

## Uninstall

- **Windows:** Settings, then Apps, then Installed apps, then Cinder, then Uninstall. Your Cinder settings stay in
  `%APPDATA%\Cinder`; delete that folder too if you want everything gone. If you turned on NVIDIA tuning, the
  uninstaller asks Windows' permission to remove its background task; it's simplest to turn NVIDIA tuning off in
  Cinder's Settings first.
- **Linux:** In Cinder, go to **Settings**, then **Troubleshooting**, then **Uninstall**. If you set up the
  background service, it asks for your password to remove that too.

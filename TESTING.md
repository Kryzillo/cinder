# Testing Cinder

Thanks for trying Cinder. It shows what your processor (CPU) and graphics card (GPU) are doing: temperatures,
power, clock speeds, fan speeds and which programs are busy. This is a test version, so some things may be
wrong or missing. The most useful thing you can do is tell me when something looks off.

Installing it takes a few minutes. The first list needs a game of about 10 minutes and a restart, so go through it
while you use your PC as usual. Everything after that list is optional: pick what fits your PC.

## 1. Install it

### Windows 10 or 11

1. Download `Cinder-…-Setup-x64.exe`.
2. Double-click it. Windows will probably show a blue box that says **"Windows protected your PC"**. That's
   because the app isn't signed with a paid certificate yet. Click **More info**, then **Run anyway**.
3. Click through the installer. It doesn't need an administrator password.
4. Cinder opens at the end. It's also in the Start menu.

Don't want to install anything? Download `Cinder-…-windows-x64-portable.zip` instead, unzip it and double-click
`cinder.exe`. If an older Cinder is open, quit it first (Ctrl+Q): otherwise you only get its window again.

### Linux (including SteamOS desktop mode)

1. If an older Cinder is open, quit it first (Ctrl+Q).
2. Download `Cinder-…-linux-x86_64.tar.gz` and extract it (right-click it, then **Extract**).
3. Open the extracted folder and double-click `cinder`. If your file manager asks, choose **Run** or
   **Execute**.
4. Cinder offers to install itself at the top of the window. Click **Install**. It's then in your app menu and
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
      each one there? (On Linux the resolution needs a Wayland session; without one the page says so.)
- [ ] **Overview → Disk**: are all your drives there, with believable temperatures? (Spinning hard drives show
      none on purpose.)
- [ ] Linux only: Cinder draws its own window bar. Can you move the window by dragging the top, resize it from
      the edges, and use the minimize, maximize and close buttons at the top right?
- [ ] **Settings**: turn on **Open at login**, restart your computer, and check that Cinder opens.
- [ ] **Settings → Keybinds**: change a few, on your own keyboard's layout too. Do the new keys work at once and after
      restarting Cinder, and does the sidebar show them when you point at a page?
- [ ] Does Cinder slow anything down or make a game stutter?
- [ ] **Game overlay** lets you show stats on top of games. Does it appear? On Windows: turn on **Show the overlay**
      at the top of the page and set the game to borderless or windowed mode. Does it show over the game, in the
      place and colors you picked? Does Alt+Shift+F9 hide and show it, and after you give it other keys in
      **Settings → Keybinds**, do those do it in the game and the old ones no longer? Does the game still get all your clicks and
      keys? For FPS, turn on **Frame rates** on the page and say yes to Windows. Does the FPS
      line match the game's own counter or another tool's?
- [ ] **Display → Variable refresh rate**: for each screen, do "Supported by", "Switched on" and "In use now" match
      what you know about it (FreeSync or G-SYNC in the monitor's menu, the setting in your graphics driver or
      desktop)? Start a full-screen game on that screen and look again: does "In use now" change? A wrong "Yes" is
      the most useful thing to report here; "Can't be verified" with a reason is expected on some PCs. On Linux, with
      the desktop's setting on, pick a refresh rate outside the monitor's range: the label at the top right of the card
      must not say "In use now". (The heading of that name further down is always there.)
- [ ] **Thermal history**: what does the **Now** card say for your processor and graphics card: "Not throttling", or
      "Not reported" with a reason? (On Windows the processor should never say "Not throttling" unless the hardware
      service reads an Intel processor's own reasons, see "Hardware sensors (Windows)" below; on a laptop it may
      say "Limited by a thermal zone of this PC".) After a long game, are there events, and do the times and the
      game's name look right? An event when nothing was hot or loaded is worth a report.
- [ ] **Tuning → Processor**: are your P-cores and E-cores labeled correctly, and do the clocks of both kinds match
      Task Manager or another tool? (Changing the settings is covered below.)
- [ ] **Network**: does it show your connection (wired or Wi-Fi), your address and your router? Click **Start**
      to run a speed test. Is the result close to your internet plan or another speed test? (It runs for a few
      seconds each way and uses up to about 800 MB on a gigabit connection.)
- [ ] **Settings → Appearance**: try **Light** and **Dark**, and look at a few pages in each. With **System**,
      does Cinder switch when you change your desktop between light and dark?

A temperature only turns red when that part is slowing itself down because it's too hot (thermal throttling), or
when it is at its limit on a PC that doesn't report throttling. For a processor the bubble then says "At its
temperature limit"; for an NVMe drive it says "At its warning temperature". Point at the (i) next to it to see the
likely reasons. If you ever see red, please send a report.

If you have another monitoring app (Task Manager's Performance tab, HWiNFO, MSI Afterburner, or Adrenalin),
compare a few numbers. Different apps disagree a little; a big difference is worth reporting.

**What would help most:** a PC with an NVIDIA card, a Ryzen processor or Intel graphics; a Windows PC with a real
graphics card; a laptop with two graphics cards; and, if you are used to changing such settings, case fans on Linux
and a small tune. None of these has been tried with this version yet. "It all worked" is a useful answer too.

## 3. More to check, if you like

The first groups change how your PC runs: fan speeds, power and clocks. Only do them if you are comfortable with
that, save your work first, and watch the temperatures. Of the later groups, the stress tests put your PC under full
load, formatting erases a whole drive, the drive benchmark writes a large temporary file, and an update replaces Cinder
itself. The others only look, or change Cinder's own settings, lists and overlay. Inside each group the most important
check comes first.

### Case fans (Linux)

Needs the background service (next group) and a motherboard with a Nuvoton fan chip; on others the **Case fans** tab
says "No case fans found". Never use the header your water pump or processor cooler is on for these checks.

- [ ] **The fan goes back to the motherboard.** Set one case fan to **Fixed** at 100% and click Apply. Then open a
      terminal and run `sudo systemctl stop cinder`. The fan must slow down to its usual speed within a few seconds.
      If it keeps roaring, or stops, restart the PC and send a report. `sudo systemctl start cinder` starts the
      service again, and the fan follows your setting again. A fan the BIOS runs at a fixed speed is expected to stay at
      full speed until you restart the PC; that needs no report.
- [ ] **After a sleep.** With a fan on a curve, let the PC sleep and wake it. Within about 10 seconds the fan must
      follow the curve again (its card shows a speed and a percentage).
- [ ] If Cinder says a fan's driver wouldn't put it back on the motherboard's control, does that fan run at full speed
      until you restart the PC, and is it back to normal afterwards?
- [ ] A fan that stops when the PC is cool: does it stay listed with 0 RPM on Overview, Performance and here, instead
      of disappearing?
- [ ] A header Cinder can only measure: does its card say "The motherboard has no speed control for this header."
      and offer no settings?

### Case fans (Windows)

In beta, and **not run on a real board yet**, so only do this if you can restart the PC when a fan misbehaves. It needs
the hardware service (see "Hardware sensors (Windows)") and a listed Nuvoton chip. Turn on **Settings → Experimental
Features → Motherboard sensors**, check that the fan speeds look right, then turn on **Case fan control**. Close the
board maker's fan program first. Never use the header your water pump or processor cooler is on.

- [ ] **It does what it says.** Set one case fan to **Fixed** at 100% and click Apply: does it speed up? At 40%, does it
      slow down, and does its card show about that percentage?
- [ ] **The fan goes back to the motherboard.** With the fan at 100%, close Cinder. Within about 20 seconds it must slow
      down to its usual speed. The same after picking **Motherboard** and clicking Apply.
- [ ] **After a crash.** With the fan at 100%, end "Cinder hardware sensors" in Task Manager's Details list (the
      cinder.exe that runs as SYSTEM). The fan must slow down within a few seconds, and **Tuning → Case fans** must say
      that the fans wait for you to click Apply again.
- [ ] **Sleep.** With the fan on a curve, let the PC sleep and wake it. Does the fan follow the curve again?
- [ ] Afterwards, turn the switch off and restart the PC: are the fans as they were before?

### Background service (Linux)

Cinder may offer to set up a background service for tuning and fan control. It asks for your password once, in a box
that shows a long technical command starting with `/bin/sh`. That's expected. You don't need the service to test
monitoring, so skip it if you're unsure.

- [ ] **Updating from an older Cinder.** Before you click **Set up…**, do your fans and your tune keep working? Does
      the Processor tab show your own limits, and not call them stock? After **Set up…**, are they still in force?
- [ ] With an older version's processor limit in force, choose **Stock settings** and **Apply** before you click
      **Set up…**: is the limit gone without a restart, or does Cinder say what to do?
- [ ] If your home folder is encrypted and **Open at login** is on: restart and sign in. Within about 10 seconds your
      tune must be applied, and Cinder must not ask you to finish setting it up.
- [ ] Ubuntu 22.04, Linux Mint 21 and their relatives: does each **Apply** ask for your password, and work? (On newer
      systems only **Set up…** should ask for it, not **Apply**.)
- [ ] A desktop that can't ask for a password (possible in a Steam Deck's Game Mode): does Cinder say so, and what to
      do next?
- [ ] After a system update, does **Tuning → Graphics** still work, or say what is missing?

### Hardware sensors (Windows)

New in Beta 0.21.0: processor temperature and power, and optionally the motherboard's fan speeds, temperatures and
voltages. **It has run on two real Windows PCs, an Intel laptop and a Ryzen desktop**, and read one motherboard chip (ITE
IT8688E). It needs the PawnIO driver from [pawnio.eu](https://pawnio.eu/) and Cinder's hardware service: leave **Show
processor temperature and power** ticked in Cinder's setup program, or install PawnIO yourself and use **Settings → Hardware
sensors → Set up…** (one Windows permission prompt). It sets nothing unless you turn on case fan control. [docs/windows-driver/install.md](docs/windows-driver/install.md) explains
every step and how to remove it all again; [docs/windows-driver/testing.md](docs/windows-driver/testing.md) has the
full checks for each kind of PC. The short version:

- [ ] **The setup program's two extras**: with both ticked, does Windows ask once, and do frame rates and the processor's
      temperature work the first time Cinder opens? Does an update from inside Cinder ask for nothing?
- [ ] **Without PawnIO**: does the Hardware sensors card say "PawnIO isn't installed", and does everything else in
      Cinder work as before?
- [ ] **Set up…**: does Windows ask for permission once (it names cinder.exe, from an unknown publisher), and does
      the card then say "Running"? If you say no at the prompt, is nothing changed?
- [ ] **Processor temperature and power**: do they match another monitoring program, run one after the other, or
      your firmware's (BIOS) hardware monitor page? On Intel also: each core's temperature, the power limits under
      **Tuning → Processor**, and the core voltages. A wrong figure is the most useful thing to report here.
- [ ] **Close Cinder**: is "Cinder hardware sensors" stopped in Windows' Services list about 20 seconds later, and
      are the readings back within a few seconds of opening Cinder again?
- [ ] **Motherboard sensor chip** (experimental; only if you are comfortable with it, and never together with the board
      maker's fan program): switch it on. Does the card name your board's chip? Do the fan speeds on the Sensors page
      match the firmware's page, and the voltages that have a name? Do the fans behave as always? If anything is odd,
      switch it off, restart the PC and send a report.
- [ ] **After a sleep**: are the readings back, with no absurd power figure?
- [ ] **After updating Cinder from 0.21.0 pre-release 1 or 2**: do the readings go on before you click **Update…**, does the
      Sensors page say that the older service doesn't read voltages, and are they there afterwards?
- [ ] **Remove**: is the service gone from Windows' Services list and `C:\Program Files\Cinder\Hardware` deleted,
      with PawnIO still installed?
- [ ] Never switch off Secure Boot, Memory Integrity or any other Windows protection for these checks. If it
      doesn't work with them on, that is the result to report.

Please send a test report afterwards, with your processor and motherboard model and what the other program or the
firmware showed.

### Motherboard sensors and fan names

The **Sensors** page, on Linux, and on Windows with **Motherboard sensors** on. This only reads.

- [ ] Compare the named voltages (+12V, +5V, +3.3V, memory) with your firmware's (BIOS) hardware monitor page. They
      should be within a few percent. A voltage that has a name and is clearly wrong is the most useful thing to report:
      no board's names have been checked against a meter or its firmware yet. Please give the exact board model.
- [ ] Is anything under "Unidentified inputs" that you can name from the firmware's page? Tell me which.
- [ ] Rename a fan with the pencil on its row. Is the new name on Sensors, Overview and Performance, and after a
      restart?
- [ ] **System → Motherboard**: is the sensor chip the right one, and does "Sensor names" say where the names come from?
- [ ] Linux with an ITE or NCT668x chip whose driver is loaded: are its fans on Overview?
      Does **Tuning → Case fans** say that Cinder only reads this chip?

### Tuning a graphics card

You don't need to test this. If you do, change one thing at a time by small amounts. **Stock settings** followed by
**Apply** undoes a tune. If the computer freezes or crashes after a tune, Cinder leaves out the risky settings (clocks
and voltage) until you apply them again. Don't use it at the same time as AMD Software's tuning, MSI Afterburner, LACT
or another tuning program. Please send a test report either way.

Every card:

- [ ] **After a crash.** If the PC ever freezes with a clock or voltage tune on: after the restart, does Overview say
      "Clock and voltage changes held back"? It must stay that way until you click **Apply full tune**. If the Processor
      tab or the tune guard offers **Apply again** meanwhile, it must say that this also puts back the graphics card's
      clock and voltage settings. (Please don't crash your PC for this.)
- [ ] Set a slightly lower power limit and Apply. Does another tool show the same limit, and does the card stay under
      it in a game? Then **Stock settings** and **Apply**: is the old limit back?
- [ ] Click **Stock settings** but don't Apply: do the sliders show stock, with "In force: …" beside what is still
      set? (Some AMD settings, such as the clocks and the fan curve, may stay where they are and say "Shown as it is
      now. Apply puts it back to stock." instead.)
- [ ] After you swapped the graphics card for another one: nothing of the old tune may be applied. AMD: does the
      Graphics tab say "The saved tune is for another graphics card", and the sidebar "Tune is for another card"?
      NVIDIA: does the tab say "The saved NVIDIA tune is for another card"? (This needs one **Apply** with this version
      while the old card is still in. An AMD tune from an older version, or an NVIDIA tune from beta.18, doesn't say
      which card it was for and could go onto the new one: choose **Stock settings** and **Apply** before you swap.)

AMD Radeon on Linux:

- [ ] Say which card you have; every generation behaves differently. RX 7000 and newer have fan controls. RX 5000 and
      6000 have clocks but no fan controls. RX 400, RX 500 and Vega have a power limit but no clock sliders. Does
      Apply work without an error?
- [ ] Ryzen laptops and the Steam Deck: the Graphics tab should say "Nothing to tune on this graphics card", and
      Steam's own power limit must stay as you set it.
- [ ] If your BIOS locks a power limit: the tune guard must not end up at "Paused: the tune kept reverting."
- [ ] After the graphics driver reset itself (the screen went black for a moment and came back): do clocks and voltage
      stay at stock until you apply again?

AMD Radeon on Windows is in beta; so far one tester has tried it, on a Radeon RX 7800 XT. It's off until you turn
on **Settings → Experimental Features → AMD GPU tuning (beta)**. Each time Cinder applies a tune, also when it starts, everything set on AMD
Software's Tuning page is reset first.

- [ ] First make a test report: it lists what your card offers, without changing anything. Then try the fan curve or a
      small power-limit change. Does AMD Software's own Tuning page show the same values?
- [ ] Sign out and back in, then restart the PC: is the tune still applied each time?
- [ ] Then memory clock, fan curve and Zero RPM, one at a time. If the driver refuses something, does the message say
      what, and is everything else applied?
- [ ] RX 6000 and 7000: can you set the minimum clock above the maximum? You shouldn't be able to.
- [ ] Uninstall Cinder with a tune applied: does AMD Software show its default values afterwards? If the PC had crashed
      with a clock tune on before that, and you install Cinder again, clocks and voltage must still be held back.
- [ ] RX 7900 XTX: does Thermal history record events while the hotspot is between 100 and 106 °C and the clock isn't
      dropping? Those would be false.

NVIDIA tuning (beta, Windows and Linux) has worked for one tester, whose card and settings aren't recorded. It may have bugs, and a bad setting can
crash or freeze your PC. It's off until you turn on **Settings → Experimental Features → NVIDIA GPU tuning (beta)**; then use the Tuning page.

- [ ] Before you turn it on: are the card's temperature, power, clocks, fan and memory readings right?
- [ ] Try a small power-limit change first, then the fan curve, then small clock offsets.
- [ ] Turn NVIDIA tuning off again: does the card run its own fans again? On Linux, also try it with a fan curve set
      and stop the background service (`sudo systemctl stop cinder`; `start` instead of `stop` starts it again). Just
      quitting Cinder isn't enough: the fan curve is meant to keep running then, on both systems.
- [ ] Windows: after updating Cinder, open Tuning and click **Update NVIDIA tuning…** once, so its background task is
      the new version too.
- [ ] Windows, if the PC ever crashed with a clock offset on: turn NVIDIA tuning off and on again. The clocks must stay
      at stock, and Cinder must say so, until you apply the tune again.
- [ ] Update NVIDIA's driver with Cinder open: do the readings come back by themselves within a few minutes,
      and does the System page show the new version?

### Processor tuning

- [ ] Windows: this sets boost and a maximum clock on Windows' active power plan. It has only run on a virtual machine.
      Set a maximum clock, Apply, and check with Task Manager that the clock really stays under it (on a processor with
      P-cores and E-cores, check the right kind of core was limited). **Stock settings** then **Apply** puts Windows'
      own values back; uninstalling Cinder does too.
- [ ] Linux: set a lower power limit (Intel) or turn boost off (AMD), Apply, and run a one-minute processor test: does
      the power, or the clock, stay under it? Does it survive a restart and a sleep?
- [ ] Linux on a Ryzen desktop: with nothing changed by you, does the Processor tab show stock values and no problem?

### PCs with two graphics cards

This includes a processor with built-in graphics beside a card. Pick the card Cinder shows under **Settings →
Troubleshooting → Graphics card**.

- [ ] On the Tuning page, is it always clear which card the settings are for? **Stock settings** and a preset must
      only change that card, and the readings beside the controls must be that card's.
- [ ] Start the graphics stress test on the card that isn't your main one. Does the test's window name that card? If the
      other card does the work, the test must end by itself with a message, and leave no line under Past results.
- [ ] Pick the other card while a graphics test runs: does the test end as "Stopped for safety"?
- [ ] Two cards of the same model (on Linux: two NVIDIA cards): the graphics test shouldn't start, and should name
      both.
- [ ] Pick the other card and back during a game: does the session keep its readings, with a short gap?
- [ ] After picking another card, do the highest values and the graphs start again?
- [ ] Windows, a Ryzen's own graphics beside another card: does the list in Settings say "(integrated)" after the
      right one?

### Laptops

- [ ] **Two graphics cards, Linux.** With nothing using the second card, open Cinder, then the System page. The card
      must stay asleep (its card on Overview says "Asleep"), and its readings must appear when a game wakes it.
- [ ] **Does Cinder keep the second card awake?** Leave the laptop on battery for 10 minutes with Cinder closed, then
      with Cinder minimized, and compare the battery use. This is a known weak spot on both systems, so numbers help.
- [ ] Linux, with two batteries: unplug the charger. Is the total on Overview's **Power** card the power of both
      together?

**Battery** (**Health → Battery**). Charging and running from the battery haven't been seen on a real laptop yet, and
no Linux laptop has run this at all, so a few minutes here help a lot:

- [ ] Do the design and full-charge capacity match another tool? (Windows: run `powercfg /batteryreport` in a terminal
      and open the file it names. Linux: `upower -d`.)
- [ ] Unplug the charger with the page open. Within about 10 seconds: does it say "discharging" and "The PC runs on
      battery", with a discharge rate and, a little later, a believable time left?
- [ ] Plug it in again below about 80%: does it say "charging", with a charge rate and the time until full?
- [ ] Is anything that your laptop doesn't report shown as 0 instead of "Not reported"?
- [ ] After a few days: do the graphs of charge, full-charge capacity and wear make sense, and does a charge count
      as one?
- [ ] Two batteries, or one you can take out while the laptop runs: is each shown, and does one you take out go?
- [ ] On a desktop, also one with a UPS or a wireless mouse: there must be no Battery part.

### Stress tests

These run the processor or the graphics card at full load. That is what they are for, but a PC with weak cooling, a
weak power supply or an unstable overclock can freeze, restart or switch off under any full load, so save your work
first. You don't need to test them. If you do, start with a 1-minute test. **Start…** shows a warning; nothing runs
until you confirm it there. Please send a test report afterwards either way.

- [ ] **It stops at its limit.** Set **Stop by itself at** to a temperature a little above what the part has when idle
      (50 °C is the lowest for a processor). The test must end as "Stopped for safety" within a few seconds of
      reaching it. On Windows Cinder can only read the processor's temperature through the hardware service (see
      "Hardware sensors (Windows)"); without it, it can't stop a processor test for heat. Does it say so before you
      start?
- [ ] Does **Stop** end the test at once, and closing Cinder too? Do the fans calm down and the usage drop?
- [ ] Does the result look right (score, highest temperature, clock, "Held back")?
- [ ] Graphics test: a second window opens and draws a moving colored pattern. Is the graphics card's usage about a
      third at Light, two thirds at Medium and near 100% at Heavy and Extreme? Closing that window should end the test
      as "Stopped early" with "You closed the test window.", not as a fault.
- [ ] Let the PC sleep during a test: after waking, is the test over ("Stopped early", because the PC slept)?
- [ ] Windows: start a test longer than your PC's sleep time and leave it alone. Does the PC stay awake until the test
      ends, and sleep as usual afterwards?
- [ ] Single core on Linux: is the busy core one of the fastest (a P-core, or a Ryzen's best core)?
- [ ] More than 64 threads: are all of them busy in an all-core test?

### Formatting a drive

The **Format…** button next to a drive on the **Drives** page erases everything on that drive, for good. You don't
need to test it. If you want to, only use an empty USB stick you don't need. Never try it on a drive with anything you
want to keep.

- [ ] Plug the stick in and wait for it to show on the Drives page (about half a minute; restart Cinder if it doesn't,
      and tell me). Read the big red warning, and check that the name and size in the box are that stick's. On Linux
      you type ERASE and may be asked for your password; on Windows, Windows' own Format window opens next.
- [ ] Is the stick usable afterwards, with the right size, and does the Drives page show its new state?
- [ ] Linux: try to close Cinder while it says "Formatting…". It must stay open and say why. The same when it is
      minimized and you close it from the taskbar: a notification must say so.
- [ ] Linux, if you are asked for your password twice: cancel the second time. The message must say that the drive was
      erased but its new partition wasn't made. Format it again to repair it.

### Updates

Once a finished version newer than yours is out (or a pre-release, with **Download pre-release versions** on in Settings → Updates):

- [ ] Does a notice appear at the top soon after Cinder starts, with your version and the new one? (**Settings →
      Updates → Check for updates** looks again.) With no newer version, does it stay quiet?
- [ ] **Download and install**, then **Restart and update**: does Cinder close, come back by itself and say it was
      updated? On Windows a small setup window with a progress bar shows in between.
- [ ] Are your settings, your tune, your history and **Open at login** as they were?
- [ ] If anything goes wrong, does Cinder still open, and does its message make sense? Please send it with a test
      report.

### Health

The **Health** page only reads. This page, the **Activity** and **Benchmark** tabs of Drives, and the Games page need
neither your password nor administrator rights, with one exception: on Windows, **Frame rates** brings up Windows' own
permission prompt, once. If Cinder asks for either anywhere else on these pages, please report it. On Windows these
pages have only run on a virtual machine with one virtual disk and no graphics card, never on a real PC, a real drive
or a real game, so every answer from a Windows PC is useful.

- [ ] Is every drive there, with the right model and size? Do its verdict, lifetime used and temperature match
      the drive maker's own tool, CrystalDiskInfo on Windows or `smartctl -a` on Linux?
- [ ] Click a drive. Do power-on time, total written and unsafe shutdowns match that tool? A 0 where the tool has
      a number, or "Good" on a drive the tool calls bad, is the most useful thing to report here.
- [ ] With a spinning hard drive that goes to sleep: does it stay asleep while Cinder is open, when another drive is
      plugged in, and when you press **Refresh**? (Its card should call the reading stale rather than wake the drive.)
- [ ] Plug in a USB drive while Cinder is open: is it on this page as soon as it is on the Drives page? Pull it out:
      does it go from both?
- [ ] A drive in a USB enclosure or behind a RAID controller: does its card say "Not available", "Needs more
      rights" or "Couldn't be read" with a reason, and never "Good"?
- [ ] Memory: on an ordinary PC the card should say "Not reported on this PC: its memory isn't error-correcting".
      If your PC has error-correcting (ECC) memory, does it show counts instead?
- [ ] A temperature marked "when read" (a hard drive, or on Windows a SATA drive that Windows has no temperature
      for) comes from the drive's last health read, not a live sensor. Is it close to what the other tool shows
      for that drive? A figure that is clearly wrong is worth a report.
- [ ] Leave Cinder open now and then for a few days: does an NVMe drive's **Wear and lifetime** card get its graph
      ("Lifetime used, <date> to <date>") after two days? (Other drives don't report lifetime used.)
- [ ] Windows: start Cinder the normal way, not "as administrator". Does any drive say "Needs more rights"?
- [ ] Linux: which drives say "Not available"? (NVMe drives need UDisks2 2.10 or newer; the card says so.)

### Crashes and errors

**Health**, then **Crashes and errors**. Please don't crash your PC for this. On the two PCs it has run on, the logs
held only program crashes and speed limits. A blue screen has been seen in a virtual machine only; a kernel panic,
hardware error or driver reset nowhere yet.

- [ ] Does every log at the top say it was read, or why not? If you know of a crash or a sudden restart in the last
      30 days, is it in the list, at the right time?
- [ ] Windows: compare with **Event Viewer** or **Reliability Monitor**. Linux: with `coredumpctl list` and
      `journalctl -k -p 4`. Is something serious missing, or is something harmless called Critical?
- [ ] Open an event. Does the category make sense, with its reason? Does **What Cinder recorded before this** show the
      right minutes, if Cinder was open then?
- [ ] If your PC ever crashes or restarts by itself while Cinder is open: start Cinder again and open the event. Are the
      last minutes before it there (the very last one or two can be missing)? Is Health marked in the sidebar, and
      does the mark go once you looked? Please send that report.
- [ ] After a normal shutdown and after a sleep: no "unexpected shutdown"?
- [ ] **Clear history**, then **Refresh**: does the list stay empty, and are the system's own logs untouched?
- [ ] **Save diagnostic report**, then open the zip and search it for your name, your PC's name, your Wi-Fi's name and a
      program that crashed. None of them should be there.
- [ ] **Settings → History and recording → Sensor log** off: does `sensor-log` in Cinder's settings folder stop
      growing?

### Performance over time

**Health**, then **Performance**. No real game has had enough sessions yet, on either system, and on Windows no game has
been played with this version at all.

- [ ] Play one game six times or more, 10 minutes or longer each, with the same settings. Until then the part should
      say how many sessions it has and why others don't count. After that: "Steady", if nothing changed?
- [ ] A false alarm, "Slower than before" when nothing changed, is the most useful thing to report. Were the sessions
      alike (same place in the game, same length)?
- [ ] If you like: lower the graphics card's power limit (see "Tuning a graphics card") for three sessions of a game
      with six before them. That is another tune, so Cinder must *not* compare them with the earlier ones.
- [ ] Change a game's resolution or quality and click **I changed this game's settings**: does the comparison start
      over, and does **Compare with older sessions again** bring it back?
- [ ] After a graphics driver update that made a game slower: is it found, and is the driver named as something that
      changed along with it?
- [ ] Laptops: are sessions on battery kept apart from those with the charger in?

### Drive activity

**Drives**, then the **Activity** tab.

- [ ] Copy a large file. Do the speed graph and **Totals** follow it, on the right drive? Is it close to Task
      Manager's Disk graph, or `iostat` on Linux? With two drives of the same model, can you tell their rows apart?
- [ ] Windows, in a country that changes its clocks: with a range from before the last change (**30 days** or
      **Custom**), are the times right, not an hour off?
- [ ] Does any drive inside the PC say "Not reported" for speed, operations or response time? On Windows
      especially, please tell me which.
- [ ] **Programs**: is the program doing the copy at or near the top? (Linux only lists your own programs. Windows
      counts everything a program reads and writes, so a download shows there too.)
- [ ] Leave Cinder open for more than five minutes, close it, open it again and pick **24 hours**: is the copy
      there, with a gap for the time Cinder was closed? (The last hour is headed "Since Cinder started…": it only has
      what Cinder has read since it started.)
- [ ] Let the PC sleep with Cinder open: is there a gap for that time, here, on Performance and in a drive's
      **Last hour** on Health, and no spike after it?
- [ ] Plug in a USB drive while Cinder is open. Is it in the drive picker, and on the Drives tab, within about half
      a minute? Pull it out: does it go?
- [ ] Set **Settings → History and recording → Drive activity** to Off: does the tab say nothing is being
      recorded, and is the earlier history still under the longer ranges?

### Drive benchmark

**Drives**, then the **Benchmark** tab. It writes a temporary file to the drive you pick, and its write tests write
more on top: the confirmation says how much before anything starts. It never touches the bare drive or your files. You
don't need to test it. If you do:

- [ ] Start with the smallest file and 5 seconds a test. **Start…** shows the space it needs and the most it will
      write: do those look right, and does nothing run before you confirm?
- [ ] Are the results in the range of another benchmark with a similar set-up (CrystalDiskMark, KDiskMark, fio)?
      Tools disagree a little; a figure several times too high that isn't marked "Cached" is worth a report. The most
      useful one: a real NVMe drive on Windows, random write with one request at a time, beside CrystalDiskMark's
      "RND4K Q1T1".
- [ ] Do the figures move while it runs? Does **Stop** end it at once and keep no result?
- [ ] Is the temporary file gone after a normal end, after Stop, and after you end Cinder from Task Manager (or
      `kill` on Linux) in the middle of a run? It is called `cinder-benchmark-….tmp`. On Windows look in
      `%LOCALAPPDATA%\Cinder\benchmark`, or in a `Cinder benchmark` folder at the top of another drive. On Linux
      there is usually nothing to find (the file has no name while it is used); on FAT, exFAT and NTFS drives look
      for a `Cinder benchmark` folder at the top of the drive. After a kill the file may stay until Cinder next
      starts: start Cinder, open the tab, and check that it goes.
- [ ] Is any test marked "Not verified"? On Windows, please tell me if every test is.
- [ ] openSUSE MicroOS or Aeon, Fedora Silverblue or Kinoite, Bazzite: is your main drive in the list, and does a run
      work?
- [ ] Run it twice with different file sizes and tick both under **Past runs**: does the comparison say what
      differs?
- [ ] While a benchmark runs, try to start a stress test: it should refuse. The Drives tab should offer no
      **Format…** button meanwhile.
- [ ] A read-only drive (a write-protected SD card or USB stick): is it listed with "This can't be benchmarked."
      and the reason? A network share or a disc shouldn't be in the list at all: only drives and the filesystems
      on them are.

### Network diagnostics

The **Network** page. It has run on two wired PCs, and a cable was pulled in a virtual machine: a connected Wi-Fi, a
pulled cable, a sleep and every notification are still to be seen on a real PC.

- [ ] **Connection details**: are the adapter, link speed, router and DNS servers right? Are the hardware address and
      the Wi-Fi name hidden until you click **Show**?
- [ ] **On Wi-Fi**: are the name, band (2.4, 5 or 6 GHz) and signal right, and does the signal fall when you walk
      away? On Windows with location access off, does the page say that this is why they are missing?
- [ ] Switch on **Monitor latency**. Is the router's average close to what `ping` says?
- [ ] **Pull the network cable** (or switch Wi-Fi off) for half a minute, then connect again. Is there one
      disconnection and one reconnection under **Errors and events**, at the right times?
- [ ] **Let the PC sleep** with monitoring on. After waking there should be a gap, not lost answers or an
      interruption.
- [ ] Switch **Network notifications** on and pull the cable again: one notification, not several?
- [ ] After more than an hour, and after a restart of Cinder: do **24 hours** and **7 days** show what was measured,
      with gaps where Cinder was closed?
- [ ] **Programs using the network** during a large download: is the program near the top, at about the right speed?
      On Windows without the FPS permission, is only the number of connections shown, with a button to allow the
      rest? (Linux leaves out UDP and other accounts' programs.)

### Game library

The **Games** page, **Library** tab. It only reads the launchers' files.

- [ ] Is every installed game listed once, with the right name? Are tools left out (Proton, Steam Linux Runtime,
      redistributables)? (A game you installed twice, with two launchers in two folders, is listed twice on
      purpose, each with its launcher and drive.)
- [ ] Windows: does an Epic Games, a GOG Galaxy and an Xbox app game each show with the right name and folder
      (open a game's options, the three dots)? Linux: the same for Heroic or Legendary games, and for Steam
      installed as a Flatpak or Snap.
- [ ] Roblox (on Linux: Sober): is it listed once, and is a session recorded while you play? On Windows, close it so that it
      stays in the background: does the session end within about half a minute?
- [ ] Point at a game: do its last session's figures match the game's page? Does **Play** start it, for each launcher you
      have? (Minecraft: Java Edition and Tarkov open their launcher.)
- [ ] Minecraft launcher: is Java Edition listed once it was started from the launcher, and recorded only while the game itself
      runs, not the launcher alone?
- [ ] Windows: are Escape from Tarkov and Arena from the Battlestate Games launcher listed, and is a raid recorded as a
      session with frame rates?
- [ ] Games on a drive you plug in or mount after Cinder started: do they appear within about a minute?
- [ ] Windows, with a drive locked by BitLocker: does the page stay free of a warning about the Xbox app?
- [ ] Does the page name the launchers it found? With a launcher it doesn't read (the EA app, Ubisoft Connect,
      Battle.net, Lutris…), does it say so and offer **Add game**?
- [ ] Install or uninstall a game with Cinder open: does the list follow within about a minute, or at once with
      **Rescan**?
- [ ] **Add game** by typing a game's folder, then rename it, hide it, bring it back from **Hidden**, and remove
      it. Restart Cinder in between: are your choices kept?
- [ ] Linux: add two games that are AppImages in the same folder. Is each one its own entry with its own sessions?
      (An AppImage you added with pre-release 1 has to be removed and added again first.)
- [ ] Steam games should show their covers, most others a tile with the name. A wrong cover is worth a report.
- [ ] Windows, with Epic Games games installed: are they listed, whichever Epic Games launcher you have (the rebuilt
      one installs under your own account)? Do their covers show, at the latest after Cinder was started once with
      the PC online (leave the Games page open for a minute)? Which launcher you have, and whether the covers came,
      is worth a line. With **Settings → Updates → Download Epic Games covers** off, the covers already there should
      stay and no new one should come.

### Game sessions

The **Games** page, **Sessions** tab, and each game's own view.

- [ ] Play a library game for a few minutes with Cinder open. Is it under **Playing now** within half a minute of
      starting? After you close it, is there exactly one session, of about the right length?
- [ ] Open the session: do the temperatures, usage and power look like what you saw? Does anything read 0 that
      should say "Not reported"?
- [ ] Linux: click **Set up FPS** on the Sessions tab, restart the PC, and play a Steam game,
      on the desktop and in Game Mode. Is the session's average FPS close to another counter's? Then switch
      **Frame rates in game sessions** off in Settings: is `~/.config/environment.d/60-cinder-fps.conf` gone?
- [ ] Linux: was a Windows game you start through Heroic, or added by hand, detected at all?
- [ ] Windows: turn on **Frame rates** on the Sessions tab, say yes to Windows if it asks, and play, without
      signing out. Are the session's average FPS and 1% low close to the game's own
      counter or another tool's?
- [ ] A game that starts through a launcher window or an anti-cheat program: one session for the game, none for
      the launcher?
- [ ] End Cinder from Task Manager (or `kill` on Linux) while the game runs, then start it again: is the session
      there, marked cut short, missing a minute at most?
- [ ] A game Cinder doesn't recognize: on the Sessions tab, **Show running programs**, add the game's program.
      Does it get a session the next time you play?
- [ ] Hide a game in the library: does it stop getting sessions? Delete one session, then **Clear this game's
      history**: do they go, and only they?
- [ ] After two sessions of one game, compare them side by side: are the differences the right way round?
- [ ] After a hot session: are its Thermal history events listed in the session, and do they name the game?

### Game overlay and displays

- [ ] Linux: if you had your own MangoHud settings, are they back after you click **Remove** on the overlay page, and
      after you uninstall Cinder?
- [ ] Windows: with FPS allowed, sign out and in twice, then run `logman query -ets` in a terminal. It should list at
      most one line that starts with "Cinder FPS", and none after Cinder was closed.
- [ ] Linux: switch on **Total power** on the Game overlay page. Is it believable in a game? It is the processor's and
      the graphics card's power added up, not the whole PC's. Without a separate graphics card it is the one figure of
      the chip that holds both; a handheld or such a laptop is the most useful place to look. With an NVIDIA or Intel
      card the line is usually left out, and the page says so.
- [ ] Give a sensor or the overlay a name in Chinese, Japanese or Korean, if you use one: is it readable in Cinder's
      window, and on Windows in the overlay over a game? (In safe mode such names show as boxes on purpose.)
- [ ] Display, with an AMD card and a FreeSync monitor set to a rate such as 59.95 or 119.998 Hz: does "Low framerate
      compensation" say what the monitor's range suggests?
- [ ] Display, with an Intel graphics card on HDMI under Linux: does it say that variable refresh works over
      DisplayPort only?

### Starting and closing

- [ ] Double-click Cinder's icon twice, quickly: one window, and not in safe mode?
- [ ] Windows: snap the window to a side, close Cinder and open it again: is it in the same place? Minimize it, close
      it from the taskbar and open it again: is it a normal window?
- [ ] Windows: disable Cinder under Task Manager's **Startup apps**. Does **Open at login** show off, and does
      switching it on in Cinder work at the next sign-in?
- [ ] Windows: pin Cinder to the taskbar from its desktop icon and start it from there: one button, not two?
- [ ] **Settings → Troubleshooting → Restart in safe mode**, then **Try normal mode**: does each work?
- [ ] **Report a bug → Open GitHub issue**: does your browser open with a filled-in page? (Nothing is sent until you
      send it there.)
- [ ] Switch on **Time of day** on the Game overlay page, then change the PC's time zone with Cinder open: does the
      clock in the preview follow?
- [ ] Update an AMD or Intel graphics driver on Windows with Cinder open: are usage and VRAM back within a few
      minutes?
- [ ] Windows with Hyper-V or a VPN: is the network speed right, and not doubled?
- [ ] Make the window as small as it goes and look at every page: is any text cut off?
- [ ] Make it as wide as it goes and look at the three Tuning tabs: are there holes between the cards, or cards that
      overlap?

### Unusual hardware

If you have one of these, a test report alone already helps:

- [ ] Intel graphics on Linux: is the card's usage close to `intel_gpu_top`, and does Processes show each program's
      share?
- [ ] Two processors: are the cores of both there, with temperatures?
- [ ] More than 64 threads: is every one of them on Overview?
- [ ] A tablet or small PC with built-in eMMC storage, or a server with an NVMe drive on two paths: is each drive
      listed once?
- [ ] Error-correcting memory that has logged errors: does Health count them?
- [ ] Windows, a volume spread over two drives: does the Drives page show it on both?

## 4. Send me a test report

Whenever something looks wrong, and once at the end even if everything was fine:

1. Go to **Settings**, then **Troubleshooting**, then click **Report a bug**.
2. Describe what happened and click **Save bug report**. A file called `Cinder-bug-report-….zip` appears on
   your Desktop, or in your home folder if there is no Desktop. If it can't be saved there, it goes into Cinder's log
   folder. The message shows where. (**Create test report**, just below, saves the same thing without a description.)
3. Send me that file however you like.

(**Health → Crashes and errors → Save diagnostic report** saves the same file too.)

**What's in it:** a summary; the crashes and errors from the system's logs, without the names of programs; your drivers'
versions; a line about each battery; your network adapters' models, link speeds and error counts; the last 3 days of
the sensor log; your hardware model names, sensor readings, Cinder's settings and logs (with the messages it showed
when something failed), and any crash details. On Linux also your desktop's name and whether it runs on Wayland or X11.
Also your saved tune, the status of the background service (on Windows, of NVIDIA tuning's background task, and the
hardware service's status file and log), the thermal
history without the names of games, the stress test results without the names of your profiles, the saved drive health
readings and benchmark results without the keys Cinder tells your drives apart by, and a few counts.

**What's never in it:** the drive activity history (it names programs), the game library, the game sessions, the
battery's and the network's history, and the servers you monitor.

**What's removed:** your user name, your computer's name, your home folder's path and other accounts' folders, email
addresses, network hardware (MAC) and IP addresses, serial numbers, unique ids, Windows account numbers and Wi-Fi names
are replaced with placeholders before the file is saved. (A stock name that identifies
nobody, such as "user" or "steamos", is left as it is.) You can open the zip and read everything in it before
sending.

Cinder never sends reports anywhere. A report only leaves your computer if you send it. (If your Desktop is
backed up to OneDrive or another cloud service, that service will copy the report like any other file.)

## If Cinder won't open or crashes

- Open it again. If it failed to start last time, it opens in **safe mode** by itself: it draws the window
  without the graphics card and skips the graphics driver add-ons. A yellow bar at the top says so.
- On Windows you can also start **Cinder (safe mode)** from the Start menu.
- On Linux, open a terminal and run `~/.local/share/cinder/cinder --safe-mode`. (If you didn't install it: open the
  terminal in the folder you extracted and run `./cinder --safe-mode`.)
- If it now works, please still create a test report. It includes details about the crash.
- Click **Try normal mode** in the yellow bar to go back.

## Uninstall

- **Windows:** In Cinder, go to **Settings**, then **Troubleshooting**, then **Uninstall** (since Beta 0.21.1), or use
  Windows' own Settings, then Apps, then Installed apps, then Cinder, then Uninstall. Both do the same. An AMD card that Cinder tuned goes
  back to AMD's default settings by itself, and Windows' power plan gets its earlier values back. The logs, crash
  reports and downloaded game covers are deleted, so if something went wrong, save a bug report first. Your settings and what Cinder recorded stay
  in `%APPDATA%\Cinder`; delete that folder too if you want everything gone.
  - If you turned on NVIDIA tuning, the uninstaller asks Windows' permission to remove its background task; it's
    simplest to turn NVIDIA tuning off in Cinder's Settings first. If another Windows account set that task up, the
    uninstaller doesn't ask, and the task stays for that account. If the PC crashed while an NVIDIA tune was on, a
    small note about it may stay in `Program Files\Cinder\NVIDIA`; delete that folder too.
  - If you set up the hardware service (Settings → Hardware sensors), the uninstaller asks Windows' permission to
    remove it, in a prompt of its own. If you say no, it stays on the PC;
    [docs/windows-driver/install.md](docs/windows-driver/install.md) says how to remove it by hand. PawnIO is never
    removed by Cinder: uninstall it from Windows' list of apps if you want it gone.
  - If you let Cinder count frames, the uninstaller asks Windows' permission to take that back.
  - If you clicked **Allow FPS…** in Beta 0.21.5 or older, your account stays in Windows' group for reading performance data. To take it out,
    open a terminal as administrator and run `net localgroup "Performance Log Users" <your account> /delete` (the
    group's name is translated on Windows in other languages).
  - The portable version: if you tuned something, click **Stock settings**, then **Apply** on that tab of the Tuning
    page. Turn off NVIDIA tuning and **Open at login**, click **Remove** on the Hardware sensors card if you set the
    hardware service up, quit Cinder (Ctrl+Q) and delete its folder. Your settings stay
    in `%APPDATA%\Cinder` and the logs and downloaded game covers in `%LOCALAPPDATA%\Cinder`; delete those folders
    too if you want everything gone.
- **Linux:** In Cinder, go to **Settings**, then **Troubleshooting**, then **Uninstall**. If you set up the
  background service, it asks for your password to remove that too. Your settings and what Cinder recorded stay in
  `~/.config/cinder` and the logs in `~/.local/state/cinder`; delete those folders too if you want everything gone.
  - If the PC crashed while a tune was on, one small file may stay in `/var/lib/cinder`, so that installing Cinder again
    doesn't put that tune's clocks and voltage straight back. You can delete it.
  - A copy you never installed has no Uninstall button: quit Cinder, run `./cinder --uninstall` in its folder (it
    removes the background service, if you set that up), then delete the folder.

## For developers: checks on a real PC

`cargo test` works on made-up files in a test home under the temporary folder and never reads the PC's own launchers
or home folder. A few ordinary tests do look at the PC's own hardware, and only read, such as
`hardware_found_again_comes_with_its_tuning_controls` (`src/sampler.rs`) and, on Windows, `a_sample_of_this_pc`
(`src/sys/windows.rs`). The tests below are marked `#[ignore]` because they read more of the PC, load it, write to it
or draw pictures. They run only when asked for by name.

Read-only checks of the PC they run on:

| Test | In | What it does |
|---|---|---|
| `live_health_of_this_pc` | `src/sys/linux/health.rs` | Reads every drive's and the memory's health through the real `busctl`. Prints no serial number or model. |
| `this_pcs_drive_counters_parse` | `src/sys/linux.rs` | Reads each drive's counters twice, three seconds apart. |
| `this_pcs_programs_are_read` | `src/procio.rs` | Reads every program's drive bytes twice, five seconds apart. Prints counts, never a name. |
| `live_programs_of_this_pc` | `src/sys/linux/gameprocs.rs` | The running programs as the session detector sees them. Prints counts. |
| `live_library` | `src/games.rs` | Scans the launchers under the home folder named by `CINDER_LIVE_HOME`. Prints counts only. |
| `this_pcs_filesystems_are_found` | `src/sys/linux/volumes.rs` | What the benchmark's picker would offer. Prints mount points, which can hold a user name. |
| `this_pcs_throttle_files_parse` | `src/sys/linux/throttle.rs` | Reads the processor's and graphics card's throttle files. |
| `live_drm_outputs_match_sysfs` | `src/sys/linux/drm.rs` | Reads each output's variable refresh properties. |
| `finding_the_hardware_again_keeps_this_pcs_clock` | `src/sampler.rs` | Finds the hardware again in the middle of a run, as after a drive is plugged in. Linux and Windows. |
| `board_rows_match_the_kernels_files` | `src/live.rs` | Compares each row of the motherboard's sensor chip with its file in `/sys`. Linux. |
| `live_logs` | `src/crashes/tests.rs` | Reads the system's logs twice, as Cinder does. Prints counts and codes, never a program's name. Linux and Windows. |
| `live_event_logs` | `src/sys/windows/crashes.rs` | Each Windows log on its own, with how long it took. Windows. |
| `live_batteries` | `src/battery.rs` | Reads each battery twice. Prints no key or serial number. Linux and Windows. |
| `live_watch` | `src/battery.rs` | The battery reader's pace over half a minute, and what it saves. Needs one battery. Linux and Windows. |
| `performance_over_time_on_real_sessions` | `src/live.rs` | What the Performance part says about the sessions and drive activity in this account's `~/.config/cinder`, which it only reads. Prints counts. Linux. |
| `this_pcs_programs` | `src/sys/linux/net.rs`, `src/sys/windows/net.rs` | What each program moves over the network. With `CINDER_NET_URL`, a file on a plain `http://` server, it downloads that and compares the bytes. On Windows it needs the FPS permission or an administrator. |
| `this_pcs_frames` | `src/fps.rs` | The frame counter for four seconds. Needs the same permission. Windows. |

Checks that load the PC, write to it or use the network:

| Test | In | What it does |
|---|---|---|
| `live_update` | `src/update/tests.rs` | Updates **the test program itself** to GitHub's newest stable release, through the window's buttons. Runs only as a copy in a folder with `cinder-e2e` in its path, with a throwaway home, built from a tree with an older version in `Cargo.toml`. |
| `a_small_real_benchmark_leaves_no_file` | `src/bench.rs` | A real benchmark in the empty folder named by `CINDER_BENCH_DIR`: a 64 MiB file, at most 224 MiB written, and a check that nothing is left. Linux and Windows. |
| `live_cpu_test` | `src/stress.rs` | A real all-core stress test for `CINDER_SECS` seconds (12 if unset) against the PC's own sensors. |
| `live_scores` | `src/stress/cpu.rs` | The processor load for five seconds on one core, then on all. |
| `live_gpu_load_runs_and_stops` | `src/stress/gpu.rs` | The graphics load on the real card: `CINDER_BIN` names the cinder program, `CINDER_LEVEL` (0 to 3) and `CINDER_SECS` the test. It opens a window. Linux. |
| `live_network` | `src/net.rs` | The adapters, and a speed test against Cloudflare. |
| `this_pcs_network` | `src/sys/linux/net.rs`, `src/sys/windows/net.rs` | The adapters' counters, ten pings each to the router, this PC and an address nobody has, and the latency monitor for 12 seconds. Prints no address. |
| `live_sensor_log_and_report` | `src/crashes/tests.rs` | The real sensors for over a minute, closing, the sensor log read back, and a report built, searched for this PC's name and crashed programs' names, and removed again. Linux and Windows. |
| `format_loop_device` | `src/format.rs` | Formats a loop device made for the test, through UDisks2. Run it from a terminal in the desktop session. |
| `live_login_item` | `src/sys/windows.rs` | Switches this account's **Open at login** on and off, also as Task Manager leaves it when it is disabled there. Leaves it off. Windows. |
| `live_open_link` | `src/sys/windows.rs` | Opens a web address with a query in this account's browser. Windows. |

End-to-end checks on a real Linux PC. They drive the sampler, the health reader, the session detector and the
benchmark the way the app does, without a window. Those in `src/live.rs` (a module that is only compiled for tests
on Linux) and the ones in `src/health.rs` and `src/pages/storage.rs` read the real game library, so they need
`CINDER_LIVE_HOME`; run one test per process, as
`CINDER_LIVE_HOME=/home/you TMPDIR=<throwaway folder> ./cinder-<hash> --ignored --nocapture <name>`.
`CINDER_READ_FILE` names a large file on a real drive, a few GB, which is only read; for the checks in
`src/live.rs`, `CINDER_READ_BLOCKS` sets how many 4 KiB blocks of it are read. Cinder looks at programs every 5 seconds, so on a
fast drive set it high enough for 15 seconds or more (3000000 on a PCIe 4.0 drive), or
`the_sampler_loop_saves_drive_activity` finds too little of the load. Run these checks one after the other: two that
start a stand-in game see each other's.

| Test | In | What it does |
|---|---|---|
| `drive_activity_over_a_window` | `src/live.rs` | Prints what Cinder counts for every drive over `CINDER_SECS` seconds (20 if unset) beside the kernel's counters, for a script to compare. Prints the drives' kernel names. |
| `nothing_is_saved_while_recording_is_off` | `src/live.rs` | With drive activity recording off, reads the large file named by `CINDER_READ_FILE` for a minute and checks that no history file is made. |
| `the_sampler_loop_saves_drive_activity` | `src/live.rs` | The sampler's own loop for 70 seconds or more while `CINDER_READ_FILE` is read: the month's file has to hold what the kernel counted. |
| `what_a_pass_costs` | `src/live.rs` | The sampler at its real pace for `CINDER_SECS` seconds (300 if unset): prints how long a pass takes, the memory used and what the history wrote. `CINDER_HIDDEN=1` measures it as with the window hidden. |
| `the_support_report_names_nothing` | `src/live.rs` | Builds a support report and searches it, the log and the files Cinder keeps for this PC's drive identifiers, home folder, user name and the names of games and programs. |
| `the_library_lists_each_game_once` | `src/live.rs` | The real library, each game once. Writes the Steam app ids (never names) to the file named by `CINDER_OUT`, if set. |
| `a_game_session_from_start_to_end` | `src/live.rs` | Starts a stand-in program the way Steam starts a real installed game, for 45 seconds, twice: one session saved, one left open and filed as cut short. |
| `the_hardware_found_again_keeps_the_clock_and_the_session` | `src/live.rs` | Finds the hardware again, as after a drive is plugged in, while a stand-in game's session is open (under 90 seconds): the samples' clock goes on, the drives keep their keys and their bytes stay the kernel's own, and the session stays one session. With `CINDER_READ_FILE`, a load reads that file meanwhile. |
| `live_all_drives_add_up_and_an_idle_drive_reads_idle` | `src/pages/storage.rs` | Draws the Activity page over the real sampler for a minute or two while `CINDER_READ_FILE` is read: all drives together are the drives added up and what the kernel counted, and a drive that did nothing reads as idle, with nothing "not reported". |
| `live_pass_saves_one_snapshot_a_day` | `src/health.rs` | The health reader's own pass on the real drives: `drive-health.json` gets one reading a drive a day and nothing that identifies a drive. |
| `live_too_little_space_and_stop_leave_nothing` | `src/bench.rs` | In `CINDER_BENCH_DIR`: a file that wouldn't fit is refused, and Stop during a write test leaves no file and no result. Writes up to 256 MiB. |
| `live_a_killed_run_leaves_nothing_the_next_start_doesnt_remove` | `src/bench.rs` | In `CINDER_BENCH_DIR`: a run killed outright leaves nothing the next start doesn't remove. Writes 64 MiB. |

Pictures and timings, drawn off screen from made-up data: `shots`, `feature_shots`, `feature_shots_of_layouts` (the
Tuning tabs and the Stress test page at 760 to 2560 px), `history_shots` and `update_pictures`
write PNGs to `SHOTS_DIR` (or `./shots`), and `frame_cost` prints what a frame of each page costs.

**Running them on a real PC, with a throwaway home folder.** Build the test program where you build Cinder, copy
that one file to the PC, and run it there with every folder it could write to pointed into a folder you delete
afterwards. The tests' home is under the temporary folder, so `TMPDIR` is the one that matters; the others are a
second guard.

```bash
cargo test --release --no-run        # prints the test program: target/release/deps/cinder-<hash>

# on the PC, next to the copied file:
T=$(mktemp -d ~/cinder-live.XXXXXX) && mkdir "$T/tmp" "$T/bench"
(
  export HOME="$T" XDG_CONFIG_HOME="$T/config" XDG_STATE_HOME="$T/state" XDG_DATA_HOME="$T/data" XDG_CACHE_HOME="$T/cache" TMPDIR="$T/tmp"
  ./cinder-<hash> --ignored --nocapture live_health
  ./cinder-<hash> --ignored --nocapture this_pcs          # the seven tests with this_pcs in their name; one pings the router
  ./cinder-<hash> --ignored --nocapture live_programs
  CINDER_LIVE_HOME=/home/you ./cinder-<hash> --ignored --nocapture live_library
  CINDER_BENCH_DIR="$T/bench" ./cinder-<hash> --ignored --nocapture a_small_real_benchmark
)
rm -rf "$T"
```

- A test's name, or the start of it, is enough. Never run `--ignored` without a name: that would start the stress
  tests, the speed test and the loop-device format as well.
- The throwaway folder is made under the real home on purpose: the benchmark measures the filesystem its folder
  is on. Put `CINDER_BENCH_DIR` on another drive to measure that one; the folder has to be empty.
- `live_library` and the end-to-end checks that need `CINDER_LIVE_HOME` look into the real home folder (they have to, to
  find the launchers), and they only read it. `performance_over_time_on_real_sessions` reads `.config/cinder` in `HOME`.
- With cargo on the PC itself, the same names work as `cargo test --release <name> -- --ignored --nocapture` with
  the same environment.
- Windows: the tests in `src/sys/linux.rs` and `src/sys/linux/`, `this_pcs_programs_are_read`,
  `live_gpu_load_runs_and_stops`, `format_loop_device` and the end-to-end checks in `src/live.rs`, `src/health.rs`
  and `src/pages/storage.rs` are for Linux. The small benchmark is the one written to be run on Windows too: set
  `TEMP` and `CINDER_BENCH_DIR` to throwaway folders first. On the Windows test VM the three benchmark checks,
  `live_library`, `finding_the_hardware_again_keeps_this_pcs_clock`, `live_network`, `live_scores`, `live_cpu_test`,
  `live_login_item` and `live_open_link` have run, beside the whole ordinary test suite; nothing else here has run on
  Windows.
- On the SteamOS test PC every check in the three tables that is for Linux has run on Beta 0.20.0's code before its
  second pre-release, except `format_loop_device` and `live_network`. For the second pre-release all of them ran
  again except `format_loop_device`; `live_network` ran too.
  `live_gpu_load_runs_and_stops` ran inside a hidden desktop session of its own, so nothing showed on the
  real screen. Results are in SUPPORT_MATRIX.md.
- Beta 0.21.0: all automatic tests passed on Linux (931 for Cinder, 64 for its background service). On a
  real Windows 11 laptop: 834 of 834. Of the checks above, the new ones for the motherboard ran on the SteamOS PC,
  the ones for the battery on the laptop, and those for the logs, the sensor log and the network on both; results are
  in SUPPORT_MATRIX.md. On Linux no battery check found a battery to read.

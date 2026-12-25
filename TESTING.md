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
- [ ] **Display → Variable refresh rate** (new in Beta 0.20.0): for each screen, do "Supported by", "Switched on"
      and "In use now" match what you know about it (FreeSync or G-SYNC in the monitor's menu, the setting in your
      graphics driver or desktop)? Start a full-screen game on that screen and look again: does "In use now" change?
      A wrong "Yes" is the most useful thing to report here; "Can't be verified" with a reason is expected on some
      PCs. On Linux, with the desktop's setting on, pick a refresh rate outside the monitor's range: the card must
      not say "In use now".
- [ ] **Thermal history** (new in Beta 0.20.0): what does the **Now** card say for your processor and graphics
      card: "Not throttling", or "Not reported" with a reason? (On Windows the processor should never say "Not
      throttling"; on a laptop it may say "Limited by a thermal zone of this PC".) After a long game, are there events, and do the
      times and the game's name look right? An event when nothing was hot or loaded is worth a report.
- [ ] **Tuning → Processor** (new in Beta 0.20.0): are your P-cores and E-cores labelled correctly, and do the
      clocks match Task Manager or another tool? (Changing the settings is covered below.)
- [ ] **Network**: does it show your connection (wired or Wi-Fi), your address and your router? Click **Start**
      to run a speed test. Is the result close to your internet plan or another speed test? (It runs for a few
      seconds each way and uses up to about 800 MB on a gigabit connection.)
- [ ] **Settings → Appearance**: try **Light** and **Dark**, and look at a few pages in each. With **System**,
      does Cinder switch when you change your desktop between light and dark?

A temperature only turns red when that part is slowing itself down because it's too hot (thermal throttling), or,
for a processor on a PC that doesn't report throttling, when it is at its temperature limit (the bubble then says
"At its temperature limit"). Point at the (i) next to it to see the likely reasons. If you ever see red, please
send a report.

If you have another monitoring app (Task Manager's Performance tab, HWiNFO, MSI Afterburner, or Adrenalin),
compare a few numbers. Different apps disagree a little; a big difference is worth reporting.

**Health, drives and games (new in Beta 0.20.0).** Five new things, each with its own list below. None of them needs
your password or administrator rights, with one exception: on Windows, **Allow FPS…** on the Games page's Sessions tab
brings up Windows' own permission prompt, once. If Cinder asks for either anywhere else on these pages, please report
it. On Windows all of this has only run on a virtual machine with one virtual disk and no graphics card, never on a
real PC, a real drive or a real game, so every answer from a Windows PC is useful, "it all worked" included.

**Health** (the **Health** page; it only reads)

- [ ] Is every drive there, with the right model and size? Do its verdict, lifetime used and temperature match
      the drive maker's own tool, CrystalDiskInfo on Windows or `smartctl -a` on Linux?
- [ ] Click a drive. Do power-on time, total written and unsafe shutdowns match that tool? A 0 where the tool has
      a number, or "Good" on a drive the tool calls bad, is the most useful thing to report here.
- [ ] A drive in a USB enclosure or behind a RAID controller: does its card say "Not available", "Needs more
      rights" or "Couldn't be read" with a reason, and never "Good"?
- [ ] Memory: on an ordinary PC the card should say "Not reported on this PC: its memory isn't error-correcting".
      If your PC has error-correcting (ECC) memory, does it show counts instead?
- [ ] With a spinning hard drive that goes to sleep: does it stay asleep while Cinder is open, and when you press
      **Refresh**? (Its card should call the reading stale rather than wake the drive.)
- [ ] A temperature marked "when read" (a hard drive, or on Windows a SATA drive that Windows has no temperature
      for) comes from the drive's last health read, not a live sensor. Is it close to what the other tool shows
      for that drive? A figure that is clearly wrong is worth a report.
- [ ] Leave Cinder open now and then for a few days: does an NVMe drive's **Wear and lifetime** card get its graph
      ("Lifetime used, <date> to <date>") after two days? (Other drives don't report lifetime used.)
- [ ] Windows: start Cinder the normal way, not "as administrator". Does any drive say "Needs more rights"?
- [ ] Linux: which drives say "Not available"? (NVMe drives need UDisks2 2.10 or newer; the card says so.)

**Drive activity** (**Drives**, then the **Activity** tab)

- [ ] Copy a large file. Do the speed graph and **Totals** follow it, on the right drive? Is it close to Task
      Manager's Disk graph, or `iostat` on Linux? With two drives of the same model, can you tell their rows apart?
- [ ] Does any drive inside the PC say "Not reported" for speed, operations or response time? On Windows
      especially, please tell me which.
- [ ] **Programs**: is the program doing the copy at or near the top? (Linux only lists your own programs. Windows
      counts everything a program reads and writes, so a download shows there too.)
- [ ] Leave Cinder open for more than five minutes, close it, open it again and pick **24 hours**: is the copy
      there, with a gap for the time Cinder was closed? (The last hour is now headed "Since Cinder started…": it
      only has what Cinder has read since it started.)
- [ ] Plug in a USB drive while Cinder is open. Is it in the drive picker, and on the Drives tab, within about half
      a minute? Pull it out: does it go? (Never tried with a real drive yet.)
- [ ] Set **Settings → History and recording → Drive activity** to Off: does the tab say nothing is being
      recorded, and is the earlier history still under the longer ranges?

**Drive benchmark** (**Drives**, then the **Benchmark** tab) writes a temporary file to the drive you pick, and
its write tests write more on top: the confirmation says how much before anything starts. It never touches the
bare drive or your files. You don't need to test it. If you do:

- [ ] Start with the smallest file and 5 seconds a test. **Start…** shows the space it needs and the most it will
      write: do those look right, and does nothing run before you confirm?
- [ ] Do the figures move while it runs? Does **Stop** end it at once and keep no result?
- [ ] Are the results in the range of another benchmark with a similar set-up (CrystalDiskMark, KDiskMark, fio)?
      Tools disagree a little; a figure several times too high that isn't marked "Cached" is worth a report.
- [ ] Is any test marked "Not verified"? On Windows, please tell me if every test is.
- [ ] Is the temporary file gone after a normal end, after Stop, and after you end Cinder from Task Manager (or
      `kill` on Linux) in the middle of a run? It is called `cinder-benchmark-….tmp`. On Windows look in
      `%LOCALAPPDATA%\Cinder\benchmark`, or in a `Cinder benchmark` folder at the top of another drive. On Linux
      there is usually nothing to find (the file has no name while it is used); on FAT, exFAT and NTFS drives look
      for a `Cinder benchmark` folder at the top of the drive. After a kill the file may stay until Cinder next
      starts: start Cinder, open the tab, and check that it goes.
- [ ] Run it twice with different file sizes and tick both under **Past runs**: does the comparison say what
      differs?
- [ ] While a benchmark runs, try to start a stress test: it should refuse. The Drives tab should offer no
      **Format…** button meanwhile.
- [ ] A read-only drive (a write-protected SD card or USB stick): is it listed with "This can't be benchmarked."
      and the reason? A network share or a disc shouldn't be in the list at all: only drives and the filesystems
      on them are.

**Game library** (the **Games** page, **Library** tab; it only reads the launchers' files)

- [ ] Is every installed game listed once, with the right name? Are tools left out (Proton, Steam Linux Runtime,
      redistributables)? (A game you installed twice, with two launchers in two folders, is listed twice on
      purpose, each with its launcher and drive.)
- [ ] Windows: does an Epic Games, a GOG Galaxy and an Xbox app game each show with the right name and folder
      (open a game's options, the three dots)? Linux: the same for Heroic or Legendary games, and for Steam
      installed as a Flatpak or Snap.
- [ ] Does the page name the launchers it found? With a launcher it doesn't read (the EA app, Ubisoft Connect,
      Battle.net, Lutris…), does it say so and offer **Add game**?
- [ ] Install or uninstall a game with Cinder open: does the list follow within about a minute, or at once with
      **Rescan**?
- [ ] **Add game** by typing a game's folder, then rename it, hide it, bring it back from **Hidden**, and remove
      it. Restart Cinder in between: are your choices kept?
- [ ] Steam games should show their covers, most others a tile with the name. A wrong cover is worth a report.

**Game sessions** (the **Games** page, **Sessions** tab, and each game's own view)

- [ ] Play a library game for a few minutes with Cinder open. Is it under **Playing now** within half a minute of
      starting? After you close it, is there exactly one session, of about the right length?
- [ ] Open the session: do the temperatures, usage and power look like what you saw? Does anything read 0 that
      should say "Not reported"?
- [ ] Linux: frame rates should say "FPS not recorded" with the reason. Was a Proton game detected at all? (No
      Proton game has been tried yet, so either answer helps.)
- [ ] Windows: the Sessions tab offers **Allow FPS…** if you haven't allowed it for the overlay already; say yes
      to Windows, sign out and back in, and play. Are the session's average FPS and 1% low close to the game's own
      counter or another tool's?
- [ ] A game that starts through a launcher window or an anti-cheat program: one session for the game, none for
      the launcher?
- [ ] End Cinder from Task Manager (or `kill` on Linux) while the game runs, then start it again: is the session
      there, marked cut short, missing a minute at most?
- [ ] A game Cinder doesn't recognise: on the Sessions tab, **Show running programs**, add the game's program.
      Does it get a session the next time you play?
- [ ] Hide a game in the library: does it stop getting sessions? Delete one session, then **Clear this game's
      history**: do they go, and only they?
- [ ] After two sessions of one game, compare them side by side: are the differences the right way round?
- [ ] After a hot session: are its Thermal history events listed in the session, and do they name the game?

**Background service (Linux only).** Cinder may offer to set up a background service for tuning and fan
control. It asks for your password once, in a box that shows a long technical command starting with
`/bin/sh`. That's expected. You don't need the service to test monitoring, so skip it if you're unsure.

**Tuning** changes clock speeds, power limits and fan curves. You don't need to test it.
If you do, change one thing at a time by small amounts. **Stock settings** followed by **Apply** undoes a
tune. If the computer freezes or crashes after a tune, Cinder leaves out the risky settings (clocks and voltage) until you apply them again.

**Processor tuning on Windows (new in Beta 0.20.0)** sets boost and a maximum clock on Windows' active power plan.
It has only run on a virtual machine. If you try it: set a maximum clock, Apply, and check with Task Manager that
the clock really stays under it (on a processor with P-cores and E-cores, check the right kind of core was
limited). **Stock settings** then **Apply** puts Windows' own values back; uninstalling Cinder does too.

**Stress tests (new in Beta 0.20.0)** run the processor or the graphics card at full load. That is what they are
for, but a PC with weak cooling, a weak power supply or an unstable overclock can freeze, restart or switch off
under any full load, so save your work first. You don't need to test them. If you do:

- Start with a 1-minute test. **Start…** shows a warning; nothing runs until you confirm it there.
- Watch the temperature and the "Stops at" limit on the page. **Stop** ends the test at once; so does closing
  Cinder. On Windows Cinder can't read the processor's temperature, so it can't stop a processor test for heat,
  and it says so before you start.
- Afterwards: does the result look right (score, highest temperature, clock, "Held back")? Did the fans calm down
  and the usage drop as soon as it ended?
- Graphics test: a second window opens and draws a moving coloured pattern. Is the graphics card's usage about a
  third at Light, two thirds at Medium and near 100% at Heavy and Extreme? Closing that window should end the test
  as "Stopped early" with "You closed the test window.", not as a fault. On a PC with two graphics cards, does the window name the card Cinder shows?
- Please send a test report after a stress test either way.

**Updates (new in Beta 0.20.0).** Once a finished version newer than yours is out (pre-releases aren't
offered):

- [ ] Does a notice appear at the top soon after Cinder starts, with your version and the new one? (**Settings →
      Updates → Check for updates** looks again.) With no newer version, does it stay quiet?
- [ ] **Download and install**, then **Restart and update**: does Cinder close, come back by itself and say it was
      updated? On Windows a small setup window with a progress bar shows in between.
- [ ] Are your settings, your tune, your history and **Open at login** as they were?
- [ ] If anything goes wrong, does Cinder still open, and does its message make sense? Please send it with a test
      report.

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
in and wait for it to show on the Drives page (about half a minute, new in Beta 0.20.0; restart Cinder if it
doesn't, and tell me), read the big red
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
Since Beta 0.20.0 also the saved drive health readings and benchmark results, without the keys Cinder tells your
drives apart by, and a few counts.

**What's never in it:** the drive activity history (it names programs), the game library and the game sessions.

**What's removed:** your user name, your computer's name, your home folder path, email addresses and network
hardware (MAC) addresses are replaced with placeholders before the file is saved. (A stock name that identifies
nobody, such as "user" or "steamos", is left as it is.) You can open the zip and read everything in it before
sending.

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

## For developers: checks on a real PC

`cargo test` never reads the PC's own hardware, launchers or home folder: it works on made-up files in a test
home under the temporary folder. The tests below are marked `#[ignore]` because they do read the PC, load it,
write to it or draw pictures. They run only when asked for by name.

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

Checks that load the PC, write to it or use the network:

| Test | In | What it does |
|---|---|---|
| `live_update` | `src/update/tests.rs` | Updates **the test program itself** to GitHub's newest stable release, through the window's buttons. Runs only as a copy in a folder with `cinder-e2e` in its path, with a throwaway home, built from a tree with an older version in `Cargo.toml`. |
| `a_small_real_benchmark_leaves_no_file` | `src/bench.rs` | A real benchmark in the empty folder named by `CINDER_BENCH_DIR`: a 64 MiB file, at most 224 MiB written, and a check that nothing is left. Linux and Windows. |
| `live_cpu_test` | `src/stress.rs` | A real all-core stress test for `CINDER_SECS` seconds (12 if unset) against the PC's own sensors. |
| `live_scores` | `src/stress/cpu.rs` | The processor load for five seconds on one core, then on all. |
| `live_gpu_load_runs_and_stops` | `src/stress/gpu.rs` | The graphics load on the real card: `CINDER_BIN` names the cinder program, `CINDER_LEVEL` (0 to 3) and `CINDER_SECS` the test. It opens a window. Linux. |
| `live_network` | `src/net.rs` | The adapters, and a speed test against Cloudflare. |
| `format_loop_device` | `src/format.rs` | Formats a loop device made for the test, through UDisks2. Run it from a terminal in the desktop session. |

End-to-end checks on a real Linux PC. They drive the sampler, the health reader, the session detector and the
benchmark the way the app does, without a window. Those in `src/live.rs` (a module that is only compiled for tests
on Linux) and the ones in `src/health.rs` and `src/pages/storage.rs` read the real game library, so they need
`CINDER_LIVE_HOME`; run one test per process, as
`CINDER_LIVE_HOME=/home/you TMPDIR=<throwaway folder> ./cinder-<hash> --ignored --nocapture <name>`.
`CINDER_READ_FILE` names a large file on a real drive, a few GB, which is only read; for the checks in
`src/live.rs`, `CINDER_READ_BLOCKS` sets how many 4 KiB blocks of it are read.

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

Pictures and timings, drawn off screen from made-up data: `shots`, `feature_shots` and `history_shots` write PNGs
to `SHOTS_DIR` (or `./shots`), and `frame_cost` prints what a frame of each page costs.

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
  ./cinder-<hash> --ignored --nocapture this_pcs          # the five read-only tests with this_pcs in their name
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
- `live_library` and the end-to-end checks that need `CINDER_LIVE_HOME` are the only ones that look into the real
  home folder (they have to, to find the launchers), and they only read it.
- With cargo on the PC itself, the same names work as `cargo test --release <name> -- --ignored --nocapture` with
  the same environment.
- Windows: the tests in `src/sys/linux.rs` and `src/sys/linux/`, `this_pcs_programs_are_read`,
  `live_gpu_load_runs_and_stops`, `format_loop_device` and the end-to-end checks in `src/live.rs`, `src/health.rs`
  and `src/pages/storage.rs` are for Linux. The small benchmark is the one written to be run on Windows too: set
  `TEMP` and `CINDER_BENCH_DIR` to throwaway folders first. On the Windows test VM the small benchmark and
  `live_network` have run, beside the whole ordinary test suite; nothing else here has run on Windows (the two
  other benchmark checks build there, but were only run on Linux).
- On the SteamOS test PC every check in the three tables has run, most of them twice (before and after the review
  fixes), except `format_loop_device` and `live_network`, which weren't part of those runs.
  `live_gpu_load_runs_and_stops` ran once, inside a hidden gamescope session of its own, so nothing showed on the
  real screen; the two newest end-to-end checks (the hardware found again mid-session, and the Activity page)
  ran once, and the first of them not since Linux began carrying the drive counters across. Results are in
  SUPPORT_MATRIX.md.

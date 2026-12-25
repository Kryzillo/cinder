# Support matrix

Only combinations Cinder has actually been run on are listed as tested. Everything else is untested, even when
the code is written for it. Last updated for **Beta 0.19.2** (the betas before it were numbered 3.0.0-beta.N).

Builds: x86-64 only. Linux binaries need glibc 2.34 or newer (Ubuntu 22.04, Debian 12, Fedora 35, RHEL/Alma/Rocky
9, SteamOS 3.5 and later); Debian 11 and Ubuntu 20.04 are too old. Windows needs Windows 10 version 1809 or newer.
Nothing is compiled for a specific CPU model.

## Tested on real hardware

| Where | Hardware | What was run | Result |
|---|---|---|---|
| SteamOS 3.9.8 (KDE Plasma 6, Wayland), real PC | Intel Core i7-12700KF, AMD Radeon RX 7900 XTX (amdgpu), ASUS board with nct6798 | `--self-test`, unit tests, screenshots of every page drawn from this PC's live sensors, install from the tarball over HW Stats 2.3.0, the app window on the real desktop, Setup of `cinder.service` | Pass: settings and tune carried over from HW Stats, the old service replaced, the tune (power limit, GPU fan curve) and a custom case-fan curve applied at start, watchdog running. Found and fixed one bug here (settings not copied when Cinder's folder already existed). Not yet run here: a reboot with the new service, a SteamOS update. |
| Same PC, beta.9 | Same | Network page reading the real adapters (2.5 GbE wired, Wi-Fi switched off), the speed test against Cloudflare from this PC, Appearance set to System reading the desktop's dark setting, screenshots of every page in light and dark, the throttling look with simulated readings | Pass. The speed test first used one connection, which read about a third of this line's speed, so it now uses six; the final version read 1,049 Mbps down and 318 Mbps up with 12 ms ping, in 7 s. Found while testing: Cloudflare refuses single downloads of 100 MB or more, and turns tests away for a while after several in a row; Cinder says so. Not run here: real thermal throttling. |
| Same PC, beta.10 | Same | Screenshots of every page in light and dark from this PC's live sensors; the title bar in a separate, hidden KWin 6.7.3 session on this PC (virtual screen, Breeze Dark and Breeze Light desktops) with Cinder set to Light, Dark and System | Pass: on the dark desktop the title bar turned light with Cinder on Light; on the light desktop it turned dark with Cinder on Dark; on System it kept the desktop's colours. Found while testing: Apply and the other main buttons lost their label once the accent became white; fixed. Not yet seen on the real desktop. |
| Same PC, beta.11 | Same | Unit tests, including new checks that every button's label stays readable (enabled and disabled, light and dark) and that a long fan name is cut short; screenshots from this PC's live sensors of the bug-report dialog with nothing typed (light and dark) and of Overview at full and narrow width; install from the tarball over beta.10; the title bar in a separate, hidden KWin 6.7.3 session (Breeze Dark and Breeze Light desktops, Cinder on Light, Dark and System) and on the real desktop | Pass: settings carried over and the background service kept working without a new Set up. In the hidden session KWin got Breeze Light for Light and Breeze Dark for Dark on both desktops, and nothing for System. There, System on the light desktop drew a dark window because that session had no desktop portal to ask (see Known limits). On the real desktop (Breeze Dark, Cinder on Light) the title bar is light. |
| Same PC, beta.14 | Same | Unit tests (new: the title bar's resize edges, the EDID reader with sample EDIDs, which drives may be formatted, /etc/fstab and boot-partition reading, Wi-Fi rates and link speeds, Overview cards fitting their text, the confirm dialogs' wait before the red button works, the Format checks with folder names that aren't UTF-8, hard drives' drivetemp sensors left off the Sensors page, a 0 or 1 Hz refresh shown as the size alone); screenshots drawn offscreen from this PC's live sensors, drives and wired adapter, of every page at full and narrow width and several in light mode, with two made-up monitors on the Display page, a made-up drive in the Format dialog (also in a 760×520 window), the End process dialog just opened (red button not yet usable) and after its wait, and a simulated spinning drive with no temperature | Pass: every drive shows its speeds and temperature; the red warning stays above the Format dialog's scrolling part at every size. Not run here: Cinder on the real desktop, so neither its own title bar (moving, resizing, maximizing, Alt+F3) nor the Display page with this PC's monitor; formatting a real drive. This PC has no spinning drive and Wi-Fi switched off. |
| Same PC, beta.15 | Same | Unit tests (new: drive kinds, partition sizes in MB and GB, every page Windows shows having a shortcut, and tests keeping out of the real home folder, checked against this PC's `cinder.log`, which the run didn't touch); screenshots drawn offscreen of the new Drives page (dark, light, a 760 px window, the whole page, and a drive past its warning temperature) with four made-up drives (a Steam drive and an empty one that may be formatted, the system drive with its reason, a spinning hard drive with no temperature), and of the System page without Format…; the real app (started on the Drives page, a change never committed) in a separate, hidden KWin session on this PC, reading this PC's own drives | Pass: the hidden session showed the three NVMe drives as they are: the Steam drive with its Games partition and 17 games, and the empty Crucial drive, each with Format…; the Samsung 980 PRO that SteamOS runs from with all eight of its partitions and "The running system uses it", and no button. Nothing was formatted, and no Format… button was pressed. Not run here: Cinder on the real desktop; a SATA, USB or spinning drive (this PC has none). |
| Same PC, beta.15 (installed from GitHub's build, in everyday use) | Same | The owner used Cinder on the real KDE desktop (its own title bar, every page including Display and Drives) and formatted a real drive with the Drives page's Format… button | Pass, as reported by the owner ("everything looks good, drive formatting works"). Which filesystem was chosen, and each title-bar action, weren't recorded separately. |
| Same PC, beta.16 | Same | Unit tests (new: the sidebar sections each form one run of pages); screenshots drawn offscreen of the grouped sidebar in dark and light mode and in a 760×520 window; the published Linux tarball's checksum, `--version` and `--self-test`; KDE's icon-changed signal (the one Cinder's installer now sends) sent to the running Plasma session | Pass for tests, screenshots and the tarball. Whether Plasma's taskbar then showed the new logo wasn't seen from here. |
| Same PC, beta.17 | Same | Unit tests (new: a zeroed GPU fan curve is never saved, the tune guard leaves clocks and voltage at stock after a GPU reset, and clocks and voltage stay held after a crash until the tune is applied again, on Linux and Windows); the published Linux tarball's checksum, `--version` and `--self-test` | Pass. Not run: a real GPU reset or crash with a tune applied, or the fan curve editor with a card that reports a zeroed curve (this PC's card has a real one). |
| Same PC, beta.18 | Same | Unit tests (new: drive PCIe links, memory modules, NVIDIA limits and the alpha switch); the published Linux tarball's checksum, `--version` and `--self-test` | Pass. Not run: the new System and Drives cards on screen, or the changed background service. |
| Same PC, Beta 0.19.0 | Same | Unit tests (new: Windows crash hold, NVIDIA fan-curve failures, an NVIDIA tune staying with its card, built-in graphics beside a card, the memory speed label); the published Linux tarball's checksum, `--version` and `--self-test`; installed from a build made on this PC | Pass. Not run: the changed background service (it needs Set up… clicked), or anything on an NVIDIA or Intel card. |
| Same PC, Beta 0.19.1 | Same | Unit tests (new: the Windows overlay drawn into a picture, triangles that share an edge); the published Linux tarball's checksum, `--version` and `--self-test`. | The overlay itself is Windows-only code; nothing new to run here. |
| Same PC, Beta 0.19.2 | Same | Unit tests (new: frames counted over the last second, account ids the FPS setup accepts, newer releases told from older); the published Linux tarball's checksum, `--version` and `--self-test`; GitHub's answer to the update check. | Pass. The Check for updates button itself wasn't clicked on Linux. |
| Same PC, Beta 0.20.0 (a build of the source, not yet released) | Same | Unit tests (new: throttle reasons decoded from each driver, the history's events, gaps and saved file, the stress runner's every way of stopping, the processor load's known answers, the graphics test's reports of a crash, hang and reset, variable refresh verdicts for every mix of support, setting and observed state (including the desktop's request contradicted by the driver or the mode), a damaged history or results file being set aside, the test window being closed by hand, the test program refusing to run unless Cinder started it, EDID ranges, Windows power-plan apply and restore against a stand-in); pictures drawn offscreen from made-up readings of Thermal history, the Stress test page in each state with its warning, Tuning → Processor and the variable refresh cards. Run on this PC's real hardware, one piece at a time, not through the app's window: the graphics load at all four levels on the RX 7900 XTX (about 35%, 75%, and 97–100% busy twice; shown, minimised, and stopped by closing its input), the processor load for 5 s single-core and all-core, a 12-second all-core processor test through the same start the warning dialog uses with this PC's real sensors feeding it (20 threads, 4.5 GHz average, 57 °C highest, fans read, the processor's throttle counters watched and reading 0 s, ended by itself), the graphics load once more after the review fixes (Light, 8 s, 33–41% busy, stopped in 20 ms; started by hand it refuses with exit code 10), the graphics card's throttle table read and decoded, Intel's throttle counter files read, and the kernel's variable refresh properties read for each output (the HDMI output lit, capable and with the desktop's request on; three DisplayPort outputs not capable). | Pass for all of those. Not run here: Cinder's window with the new pages on the real desktop, a stress test started from the page itself or one stopped by a temperature limit, a real throttling event from start to finish, the changed background service (it needs Set up… clicked, and loads the `msr` driver), so no core voltages or Intel limit reasons yet; the variable refresh card itself on screen. |
| Same PC, Beta 0.20.0's health, drive and game features (a build of the source, not yet released) | Same, by then on SteamOS 3.10.3, with its three NVMe drives, an ext4 home folder, UDisks2 2.11.2 and no error-correcting memory | Unit tests (new: drive verdicts and warnings from NVMe logs and SATA attributes, the daily readings across clock changes, memory tallies and their notifications; the benchmark against a stand-in drive: its write limit to the byte, cached and unverified marks, stopping, a sleep, a file left behind; the activity history's lines, thinning, pruning, slow periods, damaged lines and a failed write; each launcher's files from made-up installs, merged entries, renamed, hidden and hand-added games; the session detector against a made-up `/proc` with Wine programs, sessions cut short, files set aside; what a report holds). Pictures drawn offscreen from made-up data of the Health page, the Activity and Benchmark tabs, the Games page's library and sessions and the new Settings card. Run on this PC's real hardware as a release build, through the developer checks in TESTING.md, with a throwaway home folder and never through the app's window, and all of it twice: on the code before the review fixes, and again on the merged code after them. The readers one at a time: the health reader; the drive counters over three seconds; per-program reading over five seconds; the running programs the session detector sees; a read-only scan of the Steam library; which filesystems the benchmark would offer; the hardware found again mid-run (this one only on the code after the review fixes). Three comparisons with a separate script's own reading: drive activity against the kernel's counters, read every 20 ms over the same 25 seconds while a known load read a drive; every health field against UDisks2 and the kernel's sensor; the library against Steam's own files. End to end: the sampler's own loop saving drive activity while a known load read a drive, and saving nothing with recording off; the health reader's own pass writing `drive-health.json`; a stand-in program started the way Steam starts a real installed game, for 45 seconds, twice (no real game ran); a small real benchmark (64 MiB file, 2 s a test, queue depth 4), a benchmark stopped during a write test, one refused for a byte too little free space, one killed during a read test, and the sweep for a file left behind; what a sampler pass costs, over five minutes; a support report built from that home folder and searched; `--self-test`. In the second run also: the hardware found again while a session was open and a load was reading, and the Activity page itself drawn over the real sampler. | Pass for all of those, both times, after fixes. Found and fixed here: a benchmark write test that reached its write limit was timed too long, so its figure came out low (335 MB/s where the drive does about 3,400); the last hour's totals were a few bytes off the drive's own (2,457,600,080 for 2,457,600,000 read); a session's averages left out the game's first seconds and took in the idle seconds after it; and this PC, which is named after its system, lost the system's name from its support report. The figures here are the second run's. Health: all three drives read through UDisks2 with verdict Good, no warnings and every NVMe field filled; 20 fields a drive compared, none differing; UDisks2's reading was nine minutes old and Cinder showed its age; memory "Not reported on this PC"; UDisks2's own last-read time didn't move, so Cinder's read starts no new measurement. Drive activity: 2,457,600,000 bytes read on both sides, 599,999.996 operations against the kernel's 600,000, 3,354 ms taken and 3.313 s busy on both; an idle drive 0 bytes and 0 operations, with response time not reported, never 0 ms. Programs: 215 processes, 60 of them not readable (they belong to other users); the load's program was listed. Session detector: 177 of the user's programs, none from Steam or Wine, no game running. Library: 16 games from 22 Steam records in 2 library folders (five tools and one program that isn't a game left out), none listed twice, Heroic and Legendary reported as not installed, nothing written; in an earlier run all 16 covers were found and decoded. Filesystems: the home and two game-library filesystems usable; the system root, `/var` and the EFI partitions shown as not writable by this user. Benchmark: eight tests in 10.1 s on ext4; sequential read 4,111 MB/s with one request at a time and 6,829 with eight; sequential write, stopped at its write limit, 3,587 and 4,163 MB/s; random read 22,197 and 88,596 requests a second; the file and its note gone afterwards. Stop ended the run 99 ms later with no file, no note and no result; the killed run left no file and its space came back; the sweep removed a left-over file made by hand and its note, and nothing else in the folder. End to end: the saved month file held what the kernel counted, to the byte (11,468,800,000 bytes read in 2,800,000 operations), and with recording off no file was made; `drive-health.json` got one reading a drive, held nothing that identifies a drive, and a second pass the same day added nothing; the stand-in got exactly one session, opened 19 seconds after it started and closed 16 seconds after it ended, saved as 42 seconds with 43 samples and without frame rates, and the one left open was filed as cut short at the next start; the report and the log held none of the drive identifiers, the home path, the user's name or the names of games and programs. With the hardware found again mid-session, the samples kept their one-second step, the drives kept their keys, the bytes stayed the kernel's own and the session stayed one session; that one second's operations were missed (2,664,448 of 2,800,000 counted), which Linux was changed to count afterwards, checked by a unit test only. The Activity page: all drives together read 34.6 MB/s, which is the drives added up and what the kernel counted; the idle drive read 0 B, "None" for operations waiting and nothing "not reported". A pass: the session detector's look takes 1.9 ms and the per-program read 2.7 ms, each every five seconds; the lock the window draws under is held for about 0.01 ms; the history wrote 12 to 16 kB an hour. With the window counted as on screen, about every other whole pass waits 60 to 90 ms for this board's sensor chip (the case-fan read, older than these features); hidden, a pass takes 1.4 ms. `--self-test`: PASS, 65 sensors, all with a reading. Not run here: Cinder's window with the new pages on the real desktop, so no benchmark started from the page and no notification raised; a real game being detected (none was running, so only the stand-in, and no Proton game has been seen by it); a drive really plugged in or pulled out (the checks set the same flag the hot-plug check sets); a really full disk (the free space figure was made up); a second day's health reading, a month change, a month being thinned or removed; a session's screen modes (the checks are given no desktop session); a SATA, USB or spinning drive; error-correcting memory; Heroic or Legendary installs. Six changes came after the second run and were unit-tested, not run here: the Activity totals' wider name column, the "Since Cinder started" heading, hidden games left out of Add game, "When read" on the Health overview, a hard drive's note on Windows, and the drive counters carried across the hardware being found again. |
| Same PC, Beta 0.20.0's updates (a build of the source, not yet released) | Same | Unit tests (new: which release and which file, version order, GitHub's errors and rate limit, broken-off and altered downloads, a failed installation, one check per launch, the buttons). Then real updates: a test build labelled 0.19.0 found, downloaded, checked and installed the published 0.19.2 through the window's own buttons, as an unpacked folder and as an installed copy, in a throwaway home without a display. `cinder --install` over an older copy, with "Open at login" off, and into folders it can't write. | Pass. Settings and tune unchanged, "Open at login" stayed off, and a failed installation left the old programs. Not run there: the new version opening its window by itself on a real desktop. |
| Same PC, Beta 0.20.0 pre-release 1 (the published files) | Same | `install.sh` over Beta 0.19.2 in a throwaway home, `--version`, `--self-test` | Pass. Settings kept, "Open at login" stayed off, nothing newer than glibc 2.34 needed. |
| A tester's PC: Windows 11 Pro 24H2 (build 26100), Cinder beta.11 | AMD Ryzen 5 5600X, AMD Radeon RX 7800 XT (ASRock), AMD Software 26.12.1 (driver 32.0.32031.5009), Gigabyte B550 board | AMD graphics tuning from Cinder, then a test report (with `--self-test`) | Tuning passed: Cinder found all six controls (power limit, core clock, voltage, memory clock, fan curve, Zero RPM). The tester set power limit +15%, max core clock 2700 MHz, min core clock 590 MHz and max voltage 1100 mV, and the tune applied and is running. The window drew normally on the card (Vulkan, not safe mode); processor usage and clocks, memory and processes read; no CPU temperature or power, as expected on Windows. Failed: the card's own sensors. Cinder couldn't use AMD's sensor library, so it showed only Windows' basic readings (temperature, usage, clocks, fan speed, VRAM), with no hotspot or memory temperature, power or voltage. beta.11 doesn't log why; most likely its check for AMD's ID in that library never matched (see below), and beta.13 fixes that check, not yet run on the card. Also found: the report said tuning was Linux-only (fixed in beta.13). Not reported yet: re-applying at sign-in (beta.11 logs nothing when a tune applies) and whether AMD Software shows the same values. |

## Tested in virtual machines and containers

These ran the real program, but on virtual or simulated hardware: they show that Cinder starts, installs and
reads what's there, not that its readings are right on a real machine of that kind.

| Where | What was run | Result |
|---|---|---|
| Windows 11 Enterprise 26H2 (build 26300), Proxmox VM, 4 virtual cores, no graphics card (Microsoft's software renderer) | The installer GitHub builds (beta.7, on a Windows install without the Visual C++ runtime), installer (normal and silent), updating from beta.6 to beta.7 while open with window state kept, Start menu entries, open at sign-in after a reboot, every page, safe mode, single instance, window size remembered, test report, command-line options, uninstall, portable zip, 100%, 125% and 150% scaling | Pass after fixes in beta.3, beta.6 and beta.7 (End process button, window size, safe-mode shortcut, updating while Cinder runs, uninstall leftovers, GitHub's build needing the Visual C++ runtime). Processor, memory, drives, network and processes read; no GPU, CPU temperature or CPU power, as expected in a VM. |
| Same Windows VM, beta.9 (test builds, then GitHub's build) | Every page; the Network page and a speed test (854 Mbps down, 337 Mbps up, 15 ms ping); Appearance System, Light and Dark while switching Windows' app mode in Settings and through the registry; Report a bug (zip checked for names and addresses); copy and paste with other programs, Greek text included; window sizes down to the minimum; `--self-test`; GitHub's installer: silent install, `--self-test`, the window, silent uninstall (only settings left, as intended) | Pass after fixes: System appearance followed Windows one change late and the title bar could keep the old colours (Cinder now reads Windows' setting itself and sets the title bar again after a change); the addresses shown reordered every few seconds; copies never reached other programs; a word in the bug report's heading was taken for a user name. |
| Same Windows VM, beta.14 (GitHub's build) | Silent install, `--version`, `--self-test` over SSH and on the desktop, Overview, System, Display and Settings pages, Ctrl+Comma; a 1 GB virtual disk (a VHDX file inside Windows) given one NTFS volume: its Format… button, Cinder's warning, then Windows' Format window, closed without pressing Start; a double-click on Format…, and Enter twice from the keyboard; silent uninstall; portable zip `--self-test` | Pass after fixes: a double-click on Format… pressed the dialog's button and went straight to Windows' Format window (its red button now waits a moment); the basic display adapter's refresh read "1 Hz" (now the size alone); `--self-test` printed no display line without a desktop (now "none found"). C: never had a Format… button, and Windows' window opened on the right drive letter. Nothing was formatted. |
| Same Windows VM, beta.15 (GitHub's build, before the review fixes) | `--version`, `--self-test`; the Drives page and Overview's "All drives" link; the System page; a 1 GB virtual disk (a VHDX file inside Windows) with one NTFS volume: its card's Format… button, Cinder's warning, then Windows' Format window, closed with Esc without pressing Start | Pass: C: says "Can't be formatted: Windows runs from it" and has no button; the System page has no Format… buttons; the virtual disk's card has Format…, the warning's red button waits a moment, and Windows' window opened on that disk's letter (F:). Nothing was formatted. Not run: an empty DVD drive (the VM's drives hold ISOs) and a real second drive. |
| Same Windows VM, beta.16 (the published release files) | Checksums, silent install (now with `ChangesAssociations`), `--version`, `--self-test` over SSH, the window on the desktop, Ctrl+8, silent uninstall, portable zip `--version` and `--self-test` | Pass: install took 4 s with no restart prompt; the sidebar shows Monitor (Overview, Performance, Processes, Sensors, Network) and Hardware (System, Display, Drives) with Settings at the bottom, and no Tools section (no tunable GPU, Game overlay hidden); Ctrl+8 opened Drives once the window had focus. Not checked: whether Explorer swaps a cached old icon after an upgrade (the VM had no earlier version installed). |
| Same Windows VM, beta.17 (the published release files) | Checksums, silent install, `--version`, `--self-test` over SSH, the window on the desktop, silent uninstall, portable zip `--version` and `--self-test` | Pass: install took 4 s; the window opened on Overview. Not checked: the crash hold, which needs an AMD card with ADLX (the VM has no graphics card). |
| Same Windows VM, beta.18 (the published release files) | Checksums, silent install, `--self-test`, the System page on the desktop, NVIDIA tuning's background task set up from the installed copy, silent uninstall (which removes that task), portable zip `--self-test` | Pass. Not checked: anything on an NVIDIA card, or a drive's PCIe link (the VM has neither an NVIDIA card nor an NVMe drive). |
| Same Windows VM, Beta 0.19.0 (the published release files) | Checksums, silent install of 3.0.0-beta.18 and then 0.19.0 over it (one entry left, showing 0.19.0), `--version`, `--self-test`, the window on the desktop, silent uninstall, portable zip `--version` and `--self-test`; the event-log question the crash hold asks, run by hand | Pass. Not checked: anything on a graphics card (the VM has none), NVIDIA tuning's background task with this version, or the crash hold after a real crash. |
| Same Windows VM, Beta 0.19.1 (the published release files) | Checksums, silent install of 0.19.0 and then 0.19.1 over it (one entry left, showing 0.19.1), `--version`, `--self-test`, portable zip, silent uninstall. The new game overlay over the desktop: it shows what the page's preview shows, the switch and Alt+Shift+F9 hide and show it, a new position and layout apply at once and survive a restart, and a click goes through it to the window below. | The overlay over a real game; a PC with a graphics card, more than one screen or display scaling. |
| Same Windows VM, Beta 0.19.2 | The published files: checksums, silent install of 0.19.1 and then 0.19.2 over it, `--version`, `--self-test`, portable zip, the window, silent uninstall. A build of the same source (MinGW, not the published one): **Allow FPS…** through Windows' permission prompt, FPS (63–64 on a 64 Hz screen), frame time and graph for Cinder's own Direct3D 12 window after a restart, under a non-administrator sign-in; the frame counter stopping when Cinder closes and restarting after being stopped from outside; **Check for updates** in Settings. | FPS with a real game, Vulkan, OpenGL, Direct3D 9 and Microsoft Store games; the "newer release found" button on screen. |
| Same Windows VM, Beta 0.20.0 (a MinGW build of the source, not the published one, run from a folder without installing) | `--version`, `--self-test`; the window: Overview, Thermal history, Tuning → Processor and Stress test. A 1-minute all-core processor test from **Start…** through the warning to the saved result. The graphics test's own program, allowed onto the software renderer for the test, started through a pipe as Cinder does, and by hand (refused). A maximum clock of 2000 MHz applied from the Tuning page, then the uninstaller's restore step run by hand. | Pass. Thermal history says "Not reported" for both parts, with reasons. The stress page and the warning both say Cinder can't stop the test for heat; the test held 100% usage, ended by itself after 60 s, usage dropped at once and the result was saved with "not reported" where the VM has no readings. The graphics window drew its pattern with Direct3D 12, counted passes and closed cleanly. Windows' power plan showed 2000 MHz for mains and battery after Apply and its own values after the restore, with Cinder's note of them emptied. Not checked: anything needing a graphics card, a real processor (a VM's clock doesn't follow the limit), P-cores and E-cores, the installer's own uninstall step, and the variable refresh card (the VM has no monitor data). |
| Same Windows VM, Beta 0.20.0's health, drive and game features (MinGW builds of the source, not the published one, run from a folder without installing, never as administrator, under an account that is an administrator's, so not under a standard account; one virtual SATA disk, no NVMe drive, no graphics card) | The whole Windows unit-test suite; `--version`, `--self-test`; the small real benchmark check from TESTING.md; the Windows requests Cinder makes, tried by hand with the same rights. Then every new page in the window, twice: on the code before the review fixes and again on the merged code after them. Health and **Refresh**. Drives → Activity during a copy loop, the saved month file, closing with the window's X, recording switched off and on, and once left open for about eight hours. Drives → Benchmark: the smallest run from **Start…** through the confirmation, **Stop** in the middle, Cinder ended from outside in the middle, too little free space (also with the drive filled while the confirmation was open), two runs compared, and a stress test tried during a benchmark and a benchmark during a stress test. Games → Library with no launcher, then with a made-up Steam library (a registry entry and its files) and a made-up Epic Games install record, both made while Cinder ran; Add game by a typed path and from the running programs, rename, hide, show, remove, each across a restart. Games → Sessions with a made-up game (a console program that draws nothing): a session from start to end, Cinder killed in the middle, Cinder closed in the middle, two sessions compared, one deleted, a game's history and all sessions cleared. Each switch under Settings → History and recording, without a restart. A support report made with the Settings button and every file Cinder keeps, searched for the disk's serial number, the user's and computer's names, the profile path and the names of games and programs. | Pass after fixes. Unit tests: 387 passed, none failed, 12 ignored. No request was refused for lack of rights: opening the drive for queries, its power state, its description, the temperature query, the SMART verdict and attributes, the disk counters, the PhysicalDisk performance counters and the event-log question for memory errors. Found and fixed here: the SMART table showed a temperature attribute as a number in the hundreds of millions (now "31 °C"); the Temperature card said "Not reported" beside it (it now shows the attribute's, marked "when read"); on a 1280×800 screen the sidebar no longer drew its status line; the comparison said "1 runs"; Add game listed two games of one name alike; and an empty part of the last hour said Cinder took no readings then, when an earlier start of Cinder had. Health: verdict Good, SMART verdict passing, 7 attributes, bad sectors 0; lifetime used, power-on time, total read and written and both temperature limits "Not reported", nothing unavailable shown as 0; "Fails at" a dash, with the note that Windows shows those limits only to administrators; Windows' own temperature query answered without a reading. Memory: the VM's firmware claims error-correcting memory, the event log held no corrected errors, and uncorrected ones read "Not counted". Activity: speed, operations, response time, time busy and operations waiting all reported; the Totals row equalled the sum of the saved file's minutes; the copying program was named; closing wrote the unfinished minute within two seconds; 909 saved lines, none damaged; the eight hours gave 482 minutes without a gap. Benchmark: a run took 44 s; sequential read 781 and 799 MB/s, sequential write 1,198 and 1,352 MB/s (ended at its write limit), random read 3,490 and 5,294 requests a second; no test marked "Not verified" or "Cached"; the temporary file was gone after a normal end, after Stop and at once after the kill, with its note removed at the next start; too little space was refused both before Start and at the last moment, leaving nothing. Library: "No games found" and four launchers "Not found on this PC" at first; then Steam with 2 games (a tool and a Proton entry left out) and Epic Games with 1, within about 75 seconds and without Rescan; every choice kept across a restart. Sessions: the game was under Playing now within about 20 seconds; a 90-second game gave one session of 90 s with 91 samples; the kill left a session marked cut short, 29 seconds short, and the game still running got a new one; frame rates read "Not recorded" with the reason that the frame counter ran but saw no frames from this game; the frame counter stopped within 8 seconds of its switch going off. The report and the log held none of the names searched for, and no history, session or library file. Not possible there: an NVMe drive's health; a temperature and its limits from Windows; real frame rates, and the FPS permission prompt (the account already had it); any graphics card figure; the Xbox app (its folder can't be made without administrator rights) and GOG Galaxy, both only seen as "Not found on this PC"; a second, USB or spinning drive, so no drive picker, no drive plugged in and no Format… refused during a benchmark; covers; a real memory error; a health alert; a month change or old history being removed; a test marked "Not verified" or "Cached". The changes made after the second run (see the Linux PC's row) were only compiled for Windows. |
| Same Windows VM, Beta 0.20.0's updates (a MinGW build of the source labelled 0.19.0, not the published one, without administrator rights) | The Windows unit-test suite. In the window: the notice after a start, **View update**, **Download and install**, **Restart and update**, to the published 0.19.2, once as a copy installed with the setup program and once as a portable copy in a folder with a space and an accent in its name. By hand: a setup program changed after it was checked, and one that fails. A start with GitHub out of reach. | Pass. Cinder closed, was replaced by exactly the published program and opened again. Settings and saved data unchanged; "Open at login" and the desktop icon, switched off since the installation, stayed off. The changed setup program wasn't run, and after both failures the old version opened again. Without GitHub, Cinder started as usual and said nothing. |
| Same Windows VM, Beta 0.20.0 pre-release 1 (the published files) | The setup program over Beta 0.19.2, `--version`, `--self-test`, the window and its update check, the portable zip's `--self-test`, uninstall | Pass. Settings kept; it says it's the latest version while Beta 0.19.2 is the newest finished one. |
| Debian 12, Ubuntu 24.04, Fedora 45, Arch, openSUSE Tumbleweed, AlmaLinux 9.9 (containers, Xvfb, Mesa llvmpipe) | `--self-test`, install from the tarball, window open for 15 s in normal and safe mode, uninstall | Pass. |
| Debian 11 (container) | `install.sh` | Refuses with "Cinder needs a newer Linux: glibc 2.34 or later", as intended. |
| Background-service Setup script, with system commands stubbed (containers) | Ubuntu 22.04 with polkit 0.105, no systemd, Debian with `update-grub` working and failing, no AMD card | Pass: installs, refuses cleanly without systemd, never aborts on a boot-loader failure, and uninstalls everything. No real boot loader was changed. |
| Simulated sensor files (fake `/sys`) | Ryzen desktop (k10temp), Ryzen laptop with integrated graphics and battery, Ryzen AI 300, Intel graphics (i915 and xe), NVIDIA with a stand-in NVML library, a virtual machine, a laptop with two graphics cards | Pass: names, temperatures, power and the integrated/discrete split come out right. Real drivers may still differ. |

## Where beta.14's new readings come from

| | Linux | Windows |
|---|---|---|
| Display page and System → Displays | The kernel's DRM files: which ports have a monitor, and each one's EDID. On KDE Plasma (Wayland), KWin's output devices add the current mode, scale, HDR on or off and the variable refresh setting; other Wayland desktops give the current mode only. Since Beta 0.20.0 the Display page also opens `/dev/dri/cardN` read-only for a moment to read each output's variable refresh properties; nothing else in Cinder opens it. No bits per colour or colour format. | Windows' active display paths (QueryDisplayConfig): current mode, port, HDR on or off, bits per colour and colour format; the EDID from that monitor's own registry key. No scale; the variable refresh setting only with an NVIDIA or AMD card, from its driver. |
| Drive temperature | The drive's hwmon sensor: NVMe always, SATA only with the `drivetemp` module loaded. Nothing for spinning drives (`queue/rotational`). Read every 10 s. | Windows' storage temperature query (StorageDeviceTemperatureProperty), opened for queries only. Nothing for spinning drives (seek penalty). Read every 10 s. |
| Network adapter details | Link speed from the kernel (wired) or the current Wi-Fi rate (wireless extensions); the adapter's name from udev's hardware database. | Wi-Fi or wired, link speed, router and the adapter's name from GetAdaptersAddresses. |
| Formatting a drive | UDisks2 over D-Bus (busctl), with polkit asking for a password when the system wants one: erase the whole drive, then one exFAT or ext4 partition. Cinder never runs as root here. | Windows' own Format window (SHFormatDrive) for the drive's one letter, after checking it's still the same drive. |

Monitor serial numbers, and KWin's model name when it is the serial, are never kept, shown, copied or reported.

## Beta 0.20.0's health, drive and game features

What each one reads, and where it has run. None of them needs root or administrator rights or asks for them, with one
exception: frame rates in game sessions on Windows need the one-time FPS permission, which Windows asks an
administrator to approve. On Windows all of it has run, but only on the test VM: never run as administrator, one virtual
SATA disk, no NVMe drive and no graphics card. **On the VM** below means that, and each cell says what it left out.

| | Linux | Windows |
|---|---|---|
| Drive health | The system's UDisks2 service over D-Bus (`busctl`): an NVMe drive's health log (UDisks2 2.10 or newer), a SATA drive's SMART verdict and attributes. Cinder reads what UDisks2 already holds and never asks it for a new measurement. Without UDisks2: temperature, its limits and the too-hot alarm from the kernel's sensor. Tested on three NVMe drives: every field equal to UDisks2's and the kernel sensor's own. SATA and USB drives and the path without UDisks2: made-up data only. | Drives opened for queries only: an NVMe drive's health log, other drives' own verdict and SMART attributes, and the temperature limits. A spinning hard drive only when Cinder starts and on Refresh, while awake. A drive other than NVMe that Windows gives no temperature for shows the one in its own SMART attributes (194, else 190), as it was when its health was read. On the VM: the virtual SATA disk's verdict, attributes and that temperature, with no request refused. Not tested: an NVMe drive's health log, a temperature or its limits from Windows, a spinning or USB drive, any real drive. |
| Memory errors | The kernel's EDAC counters, which need error-correcting (ECC) memory and its driver. Tested only as "Not reported on this PC" (the PC has no ECC memory); counts from made-up files only. | The firmware's tables say whether the memory is ECC; corrected errors come from Windows' event log (WHEA-Logger event 47). Errors that couldn't be corrected aren't counted: Windows stops the PC instead. On the VM: its firmware claims ECC memory, and the event log was asked without administrator rights and held no errors. A real corrected error, and a PC without ECC: unit tests only. |
| Drive benchmark | A temporary file on a mounted filesystem, read and written past the cache and checked against the drive's counters in `/sys/block`. Tested: small runs on ext4 on an NVMe drive, a Stop, a killed run and the sweep for a file left behind. Btrfs, LUKS, LVM and RAID, USB drives, FAT, exFAT and NTFS: made-up data only. | A temporary file opened without buffering and deleted by Windows when closed, checked against Windows' disk counters. On the VM (NTFS on the system disk): whole runs, a Stop, a killed Cinder and too little space; Windows gave the counters without administrator rights, so every test was checked. Not tested: a real drive, a second drive (the "Cinder benchmark" folder), USB, a test marked "Cached" or "Not verified". |
| Drive activity | Each drive's `stat` file in `/sys/block`: bytes, operations, response time, busy time and queue. Tested: three NVMe drives, equal to the kernel's own counters over the same seconds, live and in the saved file. | Windows' PhysicalDisk performance counters, and its disk counters for the byte totals. On the VM: every figure reported for its one disk, and the totals equal to the saved file's. Not tested: a real drive, more than one drive, a spinning drive. |
| Drive activity per program | `/proc/<pid>/io`: bytes that reached a drive, for your own programs only. Not by drive. Tested: read on the PC, where the program behind a known load was listed and saved. | Windows' per-program I/O counters: everything a program reads and writes (files, network and devices). Not by drive. On the VM: the program doing a copy was named. |
| Game library: Steam | The client's library folder list, each game's record, its index of what is a game, and the covers it cached; the system package's, Flatpak's and Snap's folders. Tested: a read-only scan of the PC's own Steam (16 games), equal to a separate reading of Steam's files. Flatpak, Snap and older file formats: made-up data only. | The same files, found through Steam's registry entry. On the VM: a made-up library and registry entry (2 games listed, a tool and a Proton entry left out). Not tested: a real Steam install, covers. |
| Game library: Epic Games, GOG Galaxy, Xbox app | Not read on Linux (see Heroic and Legendary). | Epic's install records, GOG's registry entries and each game's own info file, the Xbox app's games folder on each drive. On the VM: a made-up Epic install record (1 game listed); GOG Galaxy and the Xbox app only as "Not found on this PC". Not tested: a real install of any of the three. |
| Game library: Heroic, Legendary | Legendary's and Heroic's lists of installed Epic and GOG games. Made-up data only: the PC has neither. | Not read. |
| Game library: others | Not read: Lutris, Bottles, itch, games added to Heroic by hand. Add them with Add game. | Not read: the EA app, Ubisoft Connect, Battle.net, Rockstar Games, Riot, Amazon Games, itch. Add them with Add game. |
| Game sessions | The user's running programs from `/proc`, matched to the library by Steam's launch line or by where the program is installed; Windows games under Wine or Proton by the path they were started with. Tested: the program list read on the PC, and a stand-in program started the way Steam starts a game, detected from start to end. A real game, and any Proton game: made-up `/proc` only. | The running programs of your account with their paths, matched by where the program is installed. On the VM: a made-up game (a console program) detected from start to end, cut short by a killed Cinder, switched off in Settings. Not tested: a real game, one that starts through a launcher or an anti-cheat program. |
| Frame rates in game sessions | Not recorded: Linux has no reliable way to count another program's frames. | From Windows' own record of every frame (the overlay's counter). Needs the one-time FPS permission (membership of Windows' Performance Log Users group) and a sign-out. On the VM: the frame counter started and stopped with the sessions and with its switch in Settings, and a program that draws nothing got "Not recorded" with the reason. Not tested: real frame rates in a session, the permission asked for from the Sessions tab. |

## Written but untested


- **Beta 0.20.0's new features on most hardware.** Run so far only as listed above (one Intel + AMD Linux PC,
  piece by piece, and a Windows VM without a graphics card). Never run on the real thing:
  - Thermal history: a real throttling event recorded from start to finish, on any PC. Throttle reasons from AMD
    processors with built-in graphics, Intel graphics, NVIDIA cards, and every Windows source (AMD's and Intel's
    drivers, NVIDIA's, firmware thermal zones). Naming the game that was running.
  - Tuning → Processor: core voltage and Intel's limit reasons (they need the changed background service), power
    limits locked by firmware, AMD processors. On Windows: a real processor obeying the limit, and which kind of
    core the two clock settings reach on a processor with P-cores and E-cores.
  - Stress tests: a full test from the page on a real Linux desktop; stopping at a real temperature limit; the
    graphics test on NVIDIA or Intel cards, on a PC with two graphics cards, on a real Windows graphics card; a real
    driver reset, crash or hang (only simulated ones).
  - Variable refresh: the card on screen on a real desktop; a monitor's rate seen varying; GNOME, wlroots, gamescope and X11 sessions; NVIDIA's and AMD's
    Windows drivers (written against their headers, checked against stand-ins only); Windows' own setting; the
    frame rate against the range.
- **Beta 0.20.0's updates**: an update between two published versions that both have the updater (0.19.2 doesn't),
  and any update on a real Windows PC, where SmartScreen or an antivirus program may have a say about the unsigned
  setup program.
- **Beta 0.20.0's health, drive and game features.** Run so far only as listed above (end to end on one Linux PC
  with three NVMe drives, without its window, and on a Windows VM with one virtual SATA disk and no graphics
  card). Never run on the real thing:
  - Windows on a real PC. The VM answered some of what wasn't known: Windows gives a SATA drive's SMART verdict
    and attributes, the benchmark's disk counters and the performance counters behind Drive activity without
    administrator rights, and deletes the benchmark's temporary file on a normal end, a Stop and a killed Cinder.
    Still not known: an NVMe drive's health log; a drive's temperature and limits from Windows; whether a sleeping
    hard drive stays asleep with Cinder open; whether WHEA-Logger event 47 is the corrected-memory event on real
    ECC hardware, and the wording on a PC without ECC; real Steam, Epic, GOG and Xbox app installs (GOG and the
    Xbox app haven't been read at all) and their covers; a real game's session and its frame rates; graphics
    card figures in a session; a second, USB or spinning drive; the wording when Windows refuses a request; a standard
    account (the VM's is an administrator's, used without administrator rights).
  - Health: SATA drives through UDisks2 (the attribute table's form is taken from its documentation), USB enclosures,
    a PC without UDisks2, error-correcting memory (the kernel's `dimm` and `rank` folders and their labels). No
    warning has been shown for a real drive and no notification raised (every drive read so far is Good),
    `drive-health.json` has been written on a real PC for one day at a time only (so no wear graph yet), and the
    estimated life left has not been seen on real data (the PC's drives are at 1 to 2% used).
  - Drive benchmark: a run started from the page on a real Linux desktop; Btrfs (copy-on-write turned off for
    the file), LUKS, LVM and RAID, USB drives, and FAT, exFAT and NTFS under Linux; a really full disk (on Linux
    the free space figure was made up; the VM's disk was filled for real); a drive unplugged, a power cut or a
    sleep in the middle of a run; a drive reaching its warning temperature during one; a test marked "Cached" or
    "Not verified".
  - Drive activity: a recording of more than a day (the longest was eight hours, on the VM); a month change, a
    real month being thinned and an old one removed; a full disk; SATA, USB, SD and spinning drives; more than
    one drive on Windows; a drive really plugged in, pulled out or swapped, on either system (on Linux the
    hardware was found again by the flag the hot-plug check sets, with the same drives).
  - Game library: Heroic and Legendary installs, Steam as a Flatpak or Snap, Steam's older file formats; the page
    in the real app on Linux, and with hundreds of games; whether Steam finishing an install is noticed without
    Rescan when it rewrites a record in place (on the VM a new record file was noticed within about a minute); a
    Steam client installed while Cinder runs, with nothing else changing.
  - Game sessions: a real game detected from start to end (only stand-in programs have been, on both systems). No
    game was running whenever the PC was looked at, so how a Proton or Wine game's programs appear is known from
    Steam's and Wine's documentation and made-up data only. The names of helper programs that don't count as the
    game (crash handlers, anti-cheat services) are from memory. A session across a sleep. The screens' modes in a
    session (the Linux checks ran without a desktop session).
  - The last changes, made after both live runs and checked by unit tests only: the drive counters carried across
    the hardware being found again (Linux), the "Since Cinder started" heading, "When read" on the Health
    overview, the Activity totals' wider name column, and hidden games left out of Add game.
These have code paths but have never been run on the real thing:

- **NVIDIA graphics cards** on Linux and Windows (NVML: temperature, power, clocks, fan, usage, VRAM, limit
  reasons). Only a stand-in library was used.
- **NVIDIA tuning (alpha)** on Linux and Windows (beta.18, off by default): power limit, core and memory clock offsets
  and the fan curve, through NVML. No NVIDIA card has run it yet. Its limits are checked by unit tests only.
- **AMD graphics cards' own sensors on Windows** (ADL sensor log: temperatures, clocks, fan, power, voltage and
  memory-controller load; usage and VRAM stay with Windows' counters). Up to beta.12 Cinder never read them, most
  likely because its check for AMD's ID didn't match the form the library uses (1002, not hex 0x1002); a tester's
  RX 7800 XT report showed only that the library wasn't used. beta.13's fix hasn't run on a real card.
- **AMD graphics tuning on Windows** (beta.8, experimental, off by default): one tester's RX 7800 XT took power
  limit, max and min core clock and max voltage through AMD's ADLX library (see above). Not yet confirmed: memory
  clock, fan curve and Zero RPM; re-applying at sign-in; the crash check that leaves out the risky settings;
  whether it works without administrator rights. The function tables were checked against AMD's ADLX 2.0 headers
  (`tools/check_adlx_vtables.py`), and on the VM, which has no AMD driver, Cinder said so and changed nothing.
  RX 500 and Vega cards stay monitoring-only.
- **The Windows game overlay over a real game** (Beta 0.19.1): only run over the desktop of a virtual machine. Borderless
  and windowed games should show it; exclusive fullscreen is expected to cover it.
- **FPS in the Windows overlay with a real game** (Beta 0.19.2): counted only for Cinder's own window on a virtual
  machine. Vulkan and OpenGL games use a different Windows record (the graphics kernel's) that nothing has exercised.
- **Intel graphics** on real Linux (i915 and xe) and Windows. Beta 0.19.0 corrected which files Linux reads, from the
  drivers' source, and added Intel's driver library (IGCL) on Windows; both ran only against simulated cards (made-up
  sensor files, and a stand-in for the library's functions).
- **Beta 0.19.0's AMD processor boost switch, favoured-core clocks, and case fans following an NVIDIA or Intel card**: checked
  by unit tests with made-up sensor files only.
- **beta.10's NVIDIA green and Intel teal** were only checked with a colour-blindness palette checker beside the
  processor's blue, not seen with a real card of either kind.
- **Real graphics cards on Windows other than one RX 7800 XT.** That card drew Cinder's window normally (Vulkan,
  not safe mode) with Cinder loading system libraries only from System32; if a driver doesn't load that way,
  Cinder falls back to safe mode.
- **Real AMD Ryzen processors** (k10temp, zenpower, amd-pstate tuning) and real laptops (battery, hybrid graphics).
- **Computers with two or more real graphics cards** (the picker in Settings → Troubleshooting).
- **Windows 10.** Only Windows 11 was run.
- **Hybrid Intel CPUs on Windows** show all cores as one kind.
- **Real desktop sessions other than SteamOS's**: GNOME, KDE on other distributions, X11. Containers only drew
  into a virtual X server.
- **Cinder's own title bar on Linux** (beta.14) under compositors other than KWin on the SteamOS PC (where its
  owner uses it daily): GNOME and other Wayland desktops, KDE on other distributions, and X11.
- **The Display page on real monitors** (beta.14) other than the SteamOS PC's one TV over HDMI. Untested: GNOME
  and other Wayland compositors (only the current mode), X11 (no compositor details), several monitors at once,
  two graphics cards, TVs over HDMI 2.1, laptops' built-in screens, and the HDR, bits per colour and colour format
  read-outs on Windows (the Windows VM has no real monitor or graphics card).
- **Formatting a drive** (beta.14, on the Drives page since beta.15) on Linux other than the SteamOS PC (where
  its owner formatted an NVMe drive with beta.15), on USB sticks, SD cards and spinning drives, and on any real
  Windows PC: on Windows the flow ran only on the VM (beta.14 from the System page, beta.15 from the Drives page)
  up to Windows' Format window, without pressing Start.
- **The Drives page on a real Windows PC** (beta.15): it ran only on the VM, whose drives are a virtual system disk
  and a VHDX file; drive kinds and temperatures from real NVMe, SATA and USB drives are untested.
- **Drive temperatures on Windows** (beta.14), **SATA drive temperatures on Linux** (`drivetemp`), and spinning
  drives showing none on either system (simulated only; the PC above has only NVMe drives).
- **Network details on Windows** (beta.14): link speed, router and adapter name have no real-PC report yet.
- **The background service and tuning on any real machine running 3.0**, including the boot-option methods for
  update-grub (Debian, Ubuntu), rpm-ostree (Fedora Atomic, Bazzite), grubby (Fedora, RHEL) and kernelstub
  (Pop!_OS).
- **Display scaling above 150%**, and 150% chosen in Windows Settings (the VM only offers it through the registry).
- **Real thermal throttling** (beta.9's red temperatures): only shown with simulated readings. Linux reads
  Intel's throttle counters and each NVMe drive's warning temperature (a Ryzen's assumed 95 °C limit only ever
  says "at its temperature limit", never throttling); the GPU uses the driver's limit reasons.
- **Wi-Fi** on the Network page (signal strength and, since beta.14, the current rate, Linux); the PC above has
  Wi-Fi switched off.
- **Appearance set to System on a light desktop, and on other desktops** (GNOME, KDE elsewhere): Linux asks the
  desktop portal; so far only this PC's dark KDE desktop has answered.
- **Updating with a full set of real settings on Windows**: beta.6 to beta.7 was tried with saved window state
  only. On Linux, beta.4 to beta.6 over HW Stats with real settings, on the PC above.

## Known limits

- Thermal history only knows what the hardware reports. Not reported: AMD desktop processors on Linux, every
  processor on Windows (where the firmware has thermal zones, a zone that is limiting is recorded, named as the
  zone's), graphics cards on nouveau or radeon, AMD cards
  older than RX 7000 on Linux. On an RX 7900 XTX the card's "hotspot" flag is known to stay set when cool, so
  Cinder ignores a temperature flag while that temperature reads more than 10 °C under its limit. Games are named
  from the library where the game is in it; failing that from Steam on Linux ("Steam game" and its number) and
  from the full-screen program on Windows (a full-screen browser counts). On Windows the library only names a game
  while Game sessions is switched on. An event that
  runs past midnight counts on the day it started. "Performance lost" is an estimate from the clock, not frames. Intel's
  counters don't say how many throttle bursts ended, so a long one that begins in the same second an earlier one
  ended shows only once its own end is counted. Events don't span a sleep.
- Processor tuning on Windows: only the active power plan, and only its main values, so Game Mode or another
  Windows power profile can override them; after switching plans, Apply again. The tab shows the mains values.
  Processors with more than two kinds of core get no clock control.
- Processor core voltage and limit reasons on Linux: Intel Core from Sandy Bridge on, with the background service; the service
  reads each core's voltage once a second, which briefly wakes idle cores. Only the first processor socket is read.
- Stress tests: the processor test is a steady full load, not a torture test (no AVX2 or AVX-512, almost no
  memory), and on Windows it can't be stopped for heat and its single-core mode isn't tied to one core. The
  graphics test doesn't detect wrong pixels or test video memory; a driver reset is only confirmed on Linux 6.14
  or newer and through Windows' event log; on a PC with two graphics cards the desktop decides which one draws
  (Cinder says so when another maker's card answered, and can't tell two cards of one maker apart). Its safety
  limits are the same defaults for every card. Scores only compare runs of the same test and level on the same PC.
  Nothing keeps the PC awake during a test; on Linux a test carries on after a sleep.
- Variable refresh: "in use now" on Linux is what the desktop asked the driver for (and only when the driver
  reports the output as capable and the mode is inside the range), not a measurement of the panel.
  The setting can only be read on KDE Plasma. AMD's Windows driver has no "active" state and Intel's reports
  nothing, so those say "Can't be verified". No frame rate on Linux. Low framerate compensation at work is an
  inference and is labelled as one.
- Health: only what a drive reports about itself. USB enclosures and RAID controllers often pass nothing on, and the
  page then says "Not available" with the reason. On Linux a reading is as fresh as UDisks2's own (about every 10
  minutes), NVMe needs UDisks2 2.10 or newer, and without UDisks2 only the temperature and its limits are shown. A
  SATA drive's wear isn't turned into a percentage: its maker-specific attributes are shown as the drive gives them,
  and its power-on time is taken to be in hours, as most drives count it. Estimated life left needs 3% of the rated
  lifetime used and 14 days of Cinder's own readings, and is the rated endurance, not a failure date. If the PC's
  clock was wrong for a few days and is then set right, up to three days of saved readings can be dropped. On Windows:
  a drive that won't say whether it spins (some USB enclosures) is treated as a hard drive, so it is read only at
  start and on Refresh and shows no live temperature (Health gives the drive's own temperature attribute, where it has
  one, as it was when its health was read) and no byte totals; a hard drive spun down by its own timer may still
  report itself awake, so starting Cinder or pressing Refresh could wake it once; memory errors that couldn't be
  corrected aren't counted; at most the newest 1,000 events are read, and errors already in the log when Cinder first
  looks are counted without a notification. Also on Windows: the limits a SATA drive sets for its attributes ("Fails
  at") are left out, because Windows shows them only to administrators; a SATA drive's cards take only its power
  cycles and bad sectors from its attributes, so power-on time can read "Not reported" on the card while the table
  below has it; and where Windows has no temperature for a drive that isn't NVMe, the one shown is the drive's own
  attribute 194 (else 190), as old as the health read and marked "when read". That attribute is read the way most
  drives fill it; a drive that fills it differently could show a wrong but believable temperature. The Drives page
  and Overview show no temperature for such a drive: they only show live ones.
- Memory errors need error-correcting memory. Without it nothing counts them, and Cinder says so instead of
  showing zero. It never infers a memory error from crashes or anything else.
- Drive benchmark: it measures through the filesystem, so encryption, the filesystem and a USB enclosure are part
  of every figure. A filesystem that doesn't allow reads and writes past the cache is refused. One that spans
  several drives can't be checked against one drive's counters: it only runs with "Run without the cache check"
  on, and its figures are marked "Not verified". The queue depth of the tests in order is fixed at 8. Windows
  doesn't tell apps about BitLocker, so BitLocker isn't noted there (a folder encrypted with Windows' own file
  encryption is), and Windows only shows that you may not
  create files when the run starts. On Linux, ZFS pools and files mounted as drives aren't offered; on FAT, exFAT
  and NTFS the file keeps its name for the run, inside a "Cinder benchmark" folder, so a killed Cinder leaves it
  until the next start, and a file left behind is only found again when the drive is mounted in the same place.
  The file size you chose goes back to 1 GiB when Cinder restarts (seen on the VM).
- Drive activity: recorded only while Cinder is open; the rest are gaps. Old activity is deleted a whole month at a
  time, when Cinder starts with recording on, once all of that month is past the limit: up to a month more than you
  chose can still be there, and nothing is deleted while recording is off. The slow-period lines are Cinder's own
  rule of thumb. A minute's busiest programs are kept only when all programs together moved 64 MB or more in it,
  and what a program did between Cinder's last look (every 5 seconds) and its exit isn't seen. Where Linux was
  told not to count for a drive (`queue/iostats` is 0), the live graphs say "Not reported" but a saved range shows
  that drive as idle. On Windows a spinning hard drive has no byte totals (Cinder doesn't open it, to leave it
  asleep), one swapped for another under the same number isn't noticed until Cinder restarts, and drive numbers
  above 31 aren't looked at. If Cinder is ended without its window closing (killed, or a logout), up to five
  minutes of drive activity and a minute of a game session are lost (seen on the VM: about four minutes, and 29
  seconds). The last hour comes from memory, so after a restart its graphs and totals hold only what this start of
  Cinder has read, even where an earlier start saved more for the same hour: the page then heads it "Since Cinder
  started…" and points to 24 hours, which has all of it. In the second in which the hardware is found again (a
  drive plugged in or pulled out, or the hardware searched again from Settings) the bytes stay exact; on Linux the operations,
  response time and busy time are carried across for every drive that is still the same drive, and on Windows
  those figures are of the short time since the new start of counting, or not reported. "Operations waiting" is the
  system's own average queue length, "Not reported" where the system doesn't count it. About one saved minute in 34
  counted 59 seconds watched instead of 60 on the VM; its bytes were exact. In a narrow window the list of slow
  response periods can cut a long drive name short, so two drives of one model can read alike there.
- Drive activity per program is never by drive: neither system says which drive a program used. Linux gives the
  figures for your own programs only; Windows counts all of a program's reading and writing, network included.
- Game library: only the launchers listed above are read. Steam's non-Steam shortcuts aren't read and Steam's own
  play time isn't taken over: time played is what Cinder recorded. Covers exist only for Steam games and Xbox
  games with a PNG logo. Two launchers' entries are joined only when they are the same folder: the same game
  installed twice, by two launchers in two folders, stays two entries, each labelled with its launcher and drive,
  with its own sessions (joining by name would also join different games that share one). Removing a game you
  added doesn't ask first; its sessions stay in the list. A launcher installed while Cinder runs is found by
  itself within about a minute where its files are in the usual place (seen on the VM with a made-up Epic Games
  record and Steam library together; Steam alone wasn't tried). On Windows a drive that appears after the last
  scan, or a Steam client installed later somewhere unusual, is found at the next Rescan or restart. Where several Steam games share one folder, Windows
  gives the session to the first by name, and on Linux such a game started outside Steam gets no session. Once a
  minute Cinder looks at the dates of a few launcher files on every fixed drive; whether that can wake a sleeping
  hard drive hasn't been checked.
- Game sessions: only while Cinder runs, and only for games in the library that aren't hidden. A sleep, or 30
  seconds without a look, ends a session; a game still running afterwards starts a new one. A game is known by
  where its program is installed, so a game in a system folder has to be added by its path, and a program whose
  path Windows won't give to Cinder (a protected or elevated one) or that runs under another account isn't seen.
  The tune's name is the one at the session's start (a change is only flagged), the screens' modes are those of
  every screen at the start, not the game's own resolution, and the drive's figures are everything read and
  written on it by any program, counted from when the session opens (about 20 seconds in). A session's times run
  from the first look that saw the game to the last, and Cinder looks every 5 seconds, so a session can come out a
  few seconds shorter than the game ran (42 seconds for a 45-second stand-in on the Linux PC). Lengths are cut to
  the minute, not rounded: a 90-second session reads "1 min".
  Frame rates: Windows only; counted from when the session opens; waits of over a
  second between frames aren't frames; lows and percentiles are within 1.5%; with several programs of one game
  drawing, the busiest counts. If Cinder is killed on Windows, the frame counter's trace ("Cinder FPS 1" on the VM) keeps
  running until Cinder is next started; a normal close stops it. While a set-aside `game-sessions.bad.json` lies in the settings folder, graph
  files that no longer belong to a session aren't cleared.
- polkit older than 0.106 (Ubuntu 22.04 and its relatives) has no rules folder, so applying a tune asks for the
  password each time instead of once at Setup.
- On Arch and other systems without `update-grub`, rpm-ostree, grubby or kernelstub, the GPU tuning boot option
  has to be added by hand; the Tuning page shows the exact text.
- Case fans can't follow Intel's integrated graphics (it has no temperature of its own on Linux); set them to follow
  the CPU.
- Intel graphics on Linux: no VRAM figures (the drivers only share them through `/dev/dri`, which Cinder's sensor reading never opens).
- AMD processors on Linux: no power limits (the kernel offers none); set PPT in the BIOS.
- Case fans are only read and controlled on Nuvoton (nct67xx) motherboard chips, not ITE or nct6687.
- On Windows, Command Prompt doesn't wait for Cinder's command-line options; use `start /wait cinder --self-test`.
- Network page on Windows: no Wi-Fi signal strength yet.
- Updates: the checksums come from the same GitHub account as the files, and nothing is signed yet, so they catch a
  damaged or swapped download, not a stolen account.
- Updates: if a new version is put in place but crashes as it starts, Cinder can't go back by itself; install the
  older one from its release page.
- Updates: a portable copy gets the new programs only, not the new README and licence files. A download is dropped if
  Cinder closes before **Restart and update**.
- Updates need curl, and `tar` on Linux. There are no files for ARM computers, so those are only told that a version
  is out.
- The speed test needs curl. Windows 10 (1803 and later), Windows 11 and SteamOS include it; a few minimal Linux
  installs don't. After several tests in a row Cloudflare turns tests away for a while; Cinder says so rather than showing a wrong figure.
- No CPU temperature on Windows, so no red throttling temperature for it (Windows gives Cinder none without a
  kernel driver).
- Spinning hard drives never show a live temperature, on purpose: asking for it can restart their spin-down timer.
  On Linux, SATA SSDs show one only with the `drivetemp` module loaded. The Health page shows the temperature
  from such a drive's last health read instead, where it has one, marked "when read".
- In a window too short for the whole page list (a maximised window on a 1280×800 screen), the list scrolls a
  little while the sidebar shows a running stress test, benchmark or recording, so its last entry is partly cut
  until you scroll. A shorter window still drops those status lines.
- On the Linux test PC (an ASUS board with a Nuvoton fan chip), reading the case fans while the window is on
  screen makes about every other reading pass wait 60 to 90 ms for the chip; with the window hidden a pass takes
  1.4 ms. Other boards haven't been measured.
- On Windows the title bar is drawn from Windows' own, sometimes stale, idea of the theme. Cinder sets it again for
  a few seconds after a theme change, but a later settings change (a new wallpaper, say) can leave it in the other
  colour until the next theme change. The window's content is unaffected.
- On Linux Cinder draws its own title bar (beta.14; before, KDE drew it in Breeze colours), so the window has no
  shadow and right-clicking the top shows no window menu; on KDE, Alt+F3 opens that menu. Not yet run on a real
  desktop.
- Display page: on Linux, no bits per colour or colour format (KDE's protocol doesn't send them, and reading them
  from the driver would mean opening `/dev/dri` for more than the variable refresh read). On Windows, no scale, and a monitor
  turned off in Windows' display settings isn't listed. With two graphics cards that both use a port name such as
  HDMI-A-1, the compositor's details go to the first. Modes listed only in a DisplayID extension aren't read.
- Formatting: whole drives only, as exFAT or ext4 on Linux (exFAT needs its mkfs tool installed; with no UDisks2
  there's no Format… button). On Windows a drive with no drive letter or several gets no button; use Disk
  Management. On Linux a GRUB boot partition that is neither mounted nor in /etc/fstab isn't recognised as one.
- With Appearance set to System, Cinder on Linux asks the desktop's settings portal for light or dark. Where no
  portal runs (some minimal window managers), it can't tell and stays dark; choose Light in Settings → Appearance
  there. Seen in a KWin session without a portal.

## Not supported

- 32-bit and ARM computers, macOS.
- Tuning Intel graphics cards, on Linux and Windows.
- On Windows: processor power limits, core voltage and case-fan control (boost and maximum clock are set through
  the power plan).
- On Windows: the game overlay over games in exclusive fullscreen (Cinder draws it from outside the game), and FPS
  for web browsers (they draw from a helper program).
- CPU temperature and power on Windows (needs a kernel driver; see RELEASE_PLAN.md).
- Game launchers other than Steam, Epic Games, GOG Galaxy and the Xbox app on Windows, and Steam, Heroic and
  Legendary on Linux. The EA app, Ubisoft Connect, Battle.net, Rockstar Games, Riot, Amazon Games, itch, Lutris
  and Bottles keep their records in forms Cinder can't open or that couldn't be checked; add their games by hand.
- Frame rates in game sessions on Linux.
- Sessions of a game installed as a Flatpak app of its own (games a Flatpak Steam starts are
  recognised by Steam's launch line instead, not tried for real): its program's path only exists inside its sandbox,
  so it can be neither picked from the running programs nor added by path.
- Drive activity per program and per drive together, on either system; on Linux, other users' and the system's
  programs.
- Benchmarking a bare drive (it would destroy what is on it), or a network, FUSE, in-memory or read-only
  filesystem.
- Memory error counts without error-correcting memory, and uncorrected memory errors on Windows.
- Starting a drive's self-test or changing a drive's settings: the Health page only reads.

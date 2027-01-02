# Support matrix

Only combinations Cinder has actually been run on are listed as tested. Everything else is untested, even when
the code is written for it. Last updated for **Beta 0.22.0**. (The betas before 0.19.0 were numbered
3.0.0-beta.N.)

Builds: x86-64 only. Linux binaries need glibc 2.34 or newer (Ubuntu 22.04, Debian 12, Fedora 35, RHEL/Alma/Rocky
9, SteamOS 3.5 and later); Debian 11 and Ubuntu 20.04 are too old. Windows needs Windows 10 version 1809 or newer.
Nothing is compiled for a specific CPU model.

## Tested on real hardware

| Where | Hardware | What was run | Result |
|---|---|---|---|
| SteamOS 3.9.8 (KDE Plasma 6, Wayland), real PC | Intel Core i7-12700KF, AMD Radeon RX 7900 XTX (amdgpu), ASUS board with nct6798 | `--self-test`, unit tests, screenshots of every page drawn from this PC's live sensors, install from the tarball over HW Stats 2.3.0, the app window on the real desktop, Setup of `cinder.service` | Pass: settings and tune carried over from HW Stats, the old service replaced, the tune (power limit, GPU fan curve) and a custom case-fan curve applied at start, watchdog running. Found and fixed one bug here (settings not copied when Cinder's folder already existed). Not yet run here: a reboot with the new service, a SteamOS update. |
| Same PC, beta.9 | Same | Network page reading the real adapters (2.5 GbE wired, Wi-Fi switched off), the speed test against Cloudflare from this PC, Appearance set to System reading the desktop's dark setting, screenshots of every page in light and dark, the throttling look with simulated readings | Pass. The speed test first used one connection, which read about a third of this line's speed, so it now uses six; the final version read 1,049 Mbps down and 318 Mbps up with 12 ms ping, in 7 s. Found while testing: Cloudflare refuses single downloads of 100 MB or more, and turns tests away for a while after several in a row; Cinder says so. Not run here: real thermal throttling. |
| Same PC, beta.10 | Same | Screenshots of every page in light and dark from this PC's live sensors; the title bar in a separate, hidden KWin 6.7.3 session on this PC (virtual screen, Breeze Dark and Breeze Light desktops) with Cinder set to Light, Dark and System | Pass: on the dark desktop the title bar turned light with Cinder on Light; on the light desktop it turned dark with Cinder on Dark; on System it kept the desktop's colors. Found while testing: Apply and the other main buttons lost their label once the accent became white; fixed. Not yet seen on the real desktop. |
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
| Same PC, Beta 0.20.0 (a build of the source, not yet released) | Same | Unit tests (new: throttle reasons decoded from each driver, the history's events, gaps and saved file, the stress runner's every way of stopping, the processor load's known answers, the graphics test's reports of a crash, hang and reset, variable refresh verdicts for every mix of support, setting and observed state (including the desktop's request contradicted by the driver or the mode), a damaged history or results file being set aside, the test window being closed by hand, the test program refusing to run unless Cinder started it, EDID ranges, Windows power-plan apply and restore against a stand-in); pictures drawn offscreen from made-up readings of Thermal history, the Stress test page in each state with its warning, Tuning → Processor and the variable refresh cards. Run on this PC's real hardware, one piece at a time, not through the app's window: the graphics load at all four levels on the RX 7900 XTX (about 35%, 75%, and 97–100% busy twice; shown, minimized, and stopped by closing its input), the processor load for 5 s single-core and all-core, a 12-second all-core processor test through the same start the warning dialog uses with this PC's real sensors feeding it (20 threads, 4.5 GHz average, 57 °C highest, fans read, the processor's throttle counters watched and reading 0 s, ended by itself), the graphics load once more after the review fixes (Light, 8 s, 33–41% busy, stopped in 20 ms; started by hand it refuses with exit code 10), the graphics card's throttle table read and decoded, Intel's throttle counter files read, and the kernel's variable refresh properties read for each output (the HDMI output lit, capable and with the desktop's request on; three DisplayPort outputs not capable). | Pass for all of those. Not run here: Cinder's window with the new pages on the real desktop, a stress test started from the page itself or one stopped by a temperature limit, a real throttling event from start to finish, the changed background service (it needs Set up… clicked, and loads the `msr` driver), so no core voltages or Intel limit reasons yet; the variable refresh card itself on screen. |
| Same PC, Beta 0.20.0's health, drive and game features (a build of the source, not yet released) | Same, by then on SteamOS 3.10.3, with its three NVMe drives, an ext4 home folder, UDisks2 2.11.2 and no error-correcting memory | Unit tests (new: drive verdicts and warnings from NVMe logs and SATA attributes, the daily readings across clock changes, memory tallies and their notifications; the benchmark against a stand-in drive: its write limit to the byte, cached and unverified marks, stopping, a sleep, a file left behind; the activity history's lines, thinning, pruning, slow periods, damaged lines and a failed write; each launcher's files from made-up installs, merged entries, renamed, hidden and hand-added games; the session detector against a made-up `/proc` with Wine programs, sessions cut short, files set aside; what a report holds). Pictures drawn offscreen from made-up data of the Health page, the Activity and Benchmark tabs, the Games page's library and sessions and the new Settings card. Run on this PC's real hardware as a release build, through the developer checks in TESTING.md, with a throwaway home folder and never through the app's window, and all of it twice: on the code before the review fixes, and again on the merged code after them. The readers one at a time: the health reader; the drive counters over three seconds; per-program reading over five seconds; the running programs the session detector sees; a read-only scan of the Steam library; which filesystems the benchmark would offer; the hardware found again mid-run (this one only on the code after the review fixes). Three comparisons with a separate script's own reading: drive activity against the kernel's counters, read every 20 ms over the same 25 seconds while a known load read a drive; every health field against UDisks2 and the kernel's sensor; the library against Steam's own files. End to end: the sampler's own loop saving drive activity while a known load read a drive, and saving nothing with recording off; the health reader's own pass writing `drive-health.json`; a stand-in program started the way Steam starts a real installed game, for 45 seconds, twice (no real game ran); a small real benchmark (64 MiB file, 2 s a test, queue depth 4), a benchmark stopped during a write test, one refused for a byte too little free space, one killed during a read test, and the sweep for a file left behind; what a sampler pass costs, over five minutes; a support report built from that home folder and searched; `--self-test`. In the second run also: the hardware found again while a session was open and a load was reading, and the Activity page itself drawn over the real sampler. | Pass for all of those, both times, after fixes. Found and fixed here: a benchmark write test that reached its write limit was timed too long, so its figure came out low (335 MB/s where the drive does about 3,400); the last hour's totals were a few bytes off the drive's own (2,457,600,080 for 2,457,600,000 read); a session's averages left out the game's first seconds and took in the idle seconds after it; and this PC, which is named after its system, lost the system's name from its support report. The figures here are the second run's. Health: all three drives read through UDisks2 with verdict Good, no warnings and every NVMe field filled; 20 fields a drive compared, none differing; UDisks2's reading was nine minutes old and Cinder showed its age; memory "Not reported on this PC"; UDisks2's own last-read time didn't move, so Cinder's read starts no new measurement. Drive activity: 2,457,600,000 bytes read on both sides, 599,999.996 operations against the kernel's 600,000, 3,354 ms taken and 3.313 s busy on both; an idle drive 0 bytes and 0 operations, with response time not reported, never 0 ms. Programs: 215 processes, 60 of them not readable (they belong to other users); the load's program was listed. Session detector: 177 of the user's programs, none from Steam or Wine, no game running. Library: 16 games from 22 Steam records in 2 library folders (five tools and one program that isn't a game left out), none listed twice, Heroic and Legendary reported as not installed, nothing written; in an earlier run all 16 covers were found and decoded. Filesystems: the home and two game-library filesystems usable; the system root, `/var` and the EFI partitions shown as not writable by this user. Benchmark: eight tests in 10.1 s on ext4; sequential read 4,111 MB/s with one request at a time and 6,829 with eight; sequential write, stopped at its write limit, 3,587 and 4,163 MB/s; random read 22,197 and 88,596 requests a second; the file and its note gone afterwards. Stop ended the run 99 ms later with no file, no note and no result; the killed run left no file and its space came back; the sweep removed a left-over file made by hand and its note, and nothing else in the folder. End to end: the saved month file held what the kernel counted, to the byte (11,468,800,000 bytes read in 2,800,000 operations), and with recording off no file was made; `drive-health.json` got one reading a drive, held nothing that identifies a drive, and a second pass the same day added nothing; the stand-in got exactly one session, opened 19 seconds after it started and closed 16 seconds after it ended, saved as 42 seconds with 43 samples and without frame rates, and the one left open was filed as cut short at the next start; the report and the log held none of the drive identifiers, the home path, the user's name or the names of games and programs. With the hardware found again mid-session, the samples kept their one-second step, the drives kept their keys, the bytes stayed the kernel's own and the session stayed one session; that one second's operations were missed (2,664,448 of 2,800,000 counted), which Linux was changed to count afterwards, checked by a unit test only. The Activity page: all drives together read 34.6 MB/s, which is the drives added up and what the kernel counted; the idle drive read 0 B, "None" for operations waiting and nothing "not reported". A pass: the session detector's look takes 1.9 ms and the per-program read 2.7 ms, each every five seconds; the lock the window draws under is held for about 0.01 ms; the history wrote 12 to 16 kB an hour. With the window counted as on screen, about every other whole pass waits 60 to 90 ms for this board's sensor chip (the case-fan read, older than these features); hidden, a pass takes 1.4 ms. `--self-test`: PASS, 65 sensors, all with a reading. Not run here: Cinder's window with the new pages on the real desktop, so no benchmark started from the page and no notification raised; a real game being detected (none was running, so only the stand-in, and no Proton game has been seen by it); a drive really plugged in or pulled out (the checks set the same flag the hot-plug check sets); a really full disk (the free space figure was made up); a second day's health reading, a month change, a month being thinned or removed; a session's screen modes (the checks are given no desktop session); a SATA, USB or spinning drive; error-correcting memory; Heroic or Legendary installs. Six changes came after the second run and were unit-tested, not run here: the Activity totals' wider name column, the "Since Cinder started" heading, hidden games left out of Add game, "When read" on the Health overview, a hard drive's note on Windows, and the drive counters carried across the hardware being found again. |
| Same PC, Beta 0.20.0's updates (a build of the source, not yet released) | Same | Unit tests (new: which release and which file, version order, GitHub's errors and rate limit, broken-off and altered downloads, a failed installation, one check per launch, the buttons). Then real updates: a test build labeled 0.19.0 found, downloaded, checked and installed the published 0.19.2 through the window's own buttons, as an unpacked folder and as an installed copy, in a throwaway home without a display. `cinder --install` over an older copy, with "Open at login" off, and into folders it can't write. | Pass. Settings and tune unchanged, "Open at login" stayed off, and a failed installation left the old programs. Not run there: the new version opening its window by itself on a real desktop. |
| Same PC, Beta 0.20.0 pre-release 1 (the published files) | Same | `install.sh` over Beta 0.19.2 in a throwaway home, `--version`, `--self-test` | Pass. Settings kept, "Open at login" stayed off, nothing newer than glibc 2.34 needed. |
| Same PC, Beta 0.20.0 pre-release 2 (a build of the source, before it was published) | Same, with its three NVMe drives | All automatic tests, Cinder's and its background service's. Pictures of the pages, drawn offscreen. The developer checks in TESTING.md, in a throwaway home folder and never through Cinder's own window: the nine that only read the PC; drive activity against the kernel's counters, over 20 seconds and while a known load read a drive; recording switched off; a stand-in program started the way Steam starts a game, for 45 seconds, twice; the hardware found again while the stand-in's session was open; the Steam library; a support report, built and searched; the processor load for 5 seconds on one core and on all, then a 12-second all-core test; the graphics load at Medium for 8 seconds and at Light and Heavy for 12; the network speed test; a small drive benchmark (64 MiB file), one stopped during a write test, one refused for a byte too little free space and one killed during a read test. `cinder --install` into an empty home folder. The packaging script. A real update from GitHub in a throwaway home folder, by a test copy labeled 0.19.0, unpacked and installed. The processor time Cinder takes with its window open and nobody using it, beside pre-release 1: 60 seconds on screen, one version at a time, twice each, in a separate, hidden KWin session on this PC; and minimized. The window left open for 90 minutes. | Pass, all automatic tests included. Drive activity: the saved minutes held what the kernel counted, exactly (2,465,095,680 bytes read in 600,091 operations), and no file was made with recording off. The stand-in got one session, opened 19 seconds after it started and closed 16 seconds after it ended, saved as 42 seconds; the one left open was filed as cut short at the next start. With the hardware found again in the middle, the samples kept their one-second step and it stayed one session. Library: 16 games. The report held no drive identifier, no home path and no name of a game or program. Processor test: 20 threads, 4.7 GHz and 111 W on average, 53 °C highest, never held back for heat, ended by itself. Graphics load: 38 to 100% busy, stopped within 40 ms. Update: 0.19.2 was offered (not the newer pre-release), downloaded, checked and put in place, with settings and tune unchanged. Benchmark: eight tests in 10.2 s on ext4; sequential read 4,108 MB/s with one request at a time and 6,838 with eight; sequential write, stopped at its write limit, 3,530 and 4,228 MB/s; random read 22,072 and 88,707 requests a second; nothing left behind after a normal end, the Stop or the kill. Window on screen: 1.6% of one processor core both times and over the 90 minutes (pre-release 1: 3.4% both times); asking this board's fan chip was the largest part of what pre-release 1 took, and Cinder now asks less often. Minimized: about 0.3%, the same as pre-release 1. Memory: about 105 MB (pre-release 1: about 97 MB), the extra for fonts for Chinese, Japanese, Korean and emoji; level at 107 MB over the last 20 of the 90 minutes. Not run here: any tune, fan or power setting written by this version, and its changed background service (it needs Set up… clicked); Cinder's window on the real desktop; a sleep; a real game; a drive plugged in or formatted; an update of the background service. |
| Same PC, Beta 0.20.0 pre-release 2 (the published files) | Same | Checksum, `install.sh` in a throwaway home and over pre-release 1 while that was running, `--version`, `--self-test` | Pass. Settings and "Open at login" kept. Not run here: the window of the published build, and its background service. |
| Same PC, Beta 0.21.0 (builds of the source, before it was published) | Same; ASUS TUF GAMING Z690-PLUS WIFI D4 (Nuvoton NCT6798D), kernel 7.3.9, a wired Intel I225-V; no battery | All automatic tests of the merged source: 931 for Cinder and 64 for its background service. The developer checks in TESTING.md, one part at a time and not through Cinder's window. Motherboard: every row beside its file in `/sys`. Crashes and errors: the real logs, 30 days back, as an ordinary account. The sensor log: the real sensors for about a minute, closing, the lines read back, and a real report searched. Performance: this PC's own saved sessions and drive activity, only read; and the session recorder for 76 seconds with a stand-in game. Network: ten pings to the router, the latency monitor for 12 seconds, the counters, and a download from a server on the local network. Pictures of the Tuning tabs and the Stress test page, drawn from made-up data. | Pass. Motherboard: 7 fans, 15 voltages and 12 temperatures equal to Linux's own figures; +12V read 12.096 V, +5V 5.040 V, 3VCC 3.296 V, standby 3.360 V, the clock battery 3.184 V and memory 1.344 V; an input stuck at 127 °C and three at 0 °C gave no reading. This shows that the values match Linux's, not that the supply names are right. Logs: 70 program crashes (69 of them from Cinder's own stress test checks, which end a stand-in on purpose) and no kernel error of the kinds Cinder lists; restarts "Not available", because the journal held only this start; kernel crash dumps "Needs more rights"; 20 ms for a scan. Report: no name of a crashed program, game or running program, no drive identifier and no home folder in it. Performance: 28 sessions of 6 games, none with readings under load yet, so every game says "Not enough sessions yet"; 9,293 lines of drive activity read in 70 ms, with too few busy days to judge a drive. Recorder: 42 s of processor load and 22 s of graphics load, with clocks, power, temperatures, 7 case fans and throttling. Network: 10 of 10 pings, 0.136 ms on average; 12 asks in 12 seconds; counters equal to `ip -s link`; a download of 20,000,205 bytes counted as 20,000,206. Not run here: the new pages in Cinder's own window; a real crash, restart or hardware error; a real game compared over time; Wi-Fi (not connected); a pulled cable; a sleep. |
| An MSI laptop: Windows 11 Home, Beta 0.21.0 (builds of the source, before it was published) | Intel Core i7-12800HX, Intel graphics only, board MS-1545, a 95 Wh battery (plugged in, at about 97%), a wired Killer E3100G 2.5G | The automatic tests. The developer checks in TESTING.md: the event logs, 30 days back, also from a task without administrator rights; the battery, the same two ways, and for half a minute as with its page on screen; the sensor log and a real report; ten pings to the router, the latency monitor for 12 seconds, the counters, the same download, and the frame counter beside it. Pictures of the Tuning tabs and the Stress test page, drawn in software from made-up data. | Automatic tests: 834 of 834 passed, 26 left out because they need a person or real use of the PC. Logs: 16 firmware speed limits, listed as 2 events, and 7 program crashes, the same counts as PowerShell's `Get-WinEvent`; no blue screen, hardware error, unexpected shutdown, driver reset or drive error in them; about 0.5 s for a scan, and a second one added nothing. Battery: design 95.0 Wh, full charge 72.762 Wh, 70.422 Wh left, 16.22 V, not charging, the same as Windows' own figures and `powercfg /batteryreport`; wear 23.4%; it reports no temperature and no charge cycles. Report: no name of a crashed program and not the PC's name. Network: 10 of 10 pings, 0.50 ms on average as administrator and 0.32 ms without; 12 asks in 12 seconds; counters equal to `Get-NetAdapterStatistics`; the download counted as 20,000,206 bytes, as administrator and as an ordinary program of an account with the FPS permission; the frame counter still recorded frames. Not run here: the new pages in Cinder's own window; charging, unplugging and time left (nobody was at the laptop); Wi-Fi (not connected); a pulled cable; a sleep; a game with this version; the motherboard's sensor chip (its switch is off). |
| SteamOS PC, the published Beta 0.21.0 files | The PC above; its real installation was left alone | The tarball's checksum; Beta 0.20.0's `install.sh`, then 0.21.0's over it, in a throwaway home folder; `--version` and `--self-test`. | Pass; the settings file was unchanged. Not run: the published build's window, Set up again for the background service, or the update from inside Cinder on Linux. |
| Windows 11 VM, the published Beta 0.21.0 files | Virtual machine without a graphics card or sensors | Checksums; the setup program over Beta 0.20.0; `--version` and `--self-test` of the installed and the portable program; the window; then the published Beta 0.20.0 updating itself to 0.21.0 from Settings → Updates. | Pass. One entry in the list of installed apps, the settings unchanged, and the new version opened by itself. |
| Windows 11 VM, Beta 0.21.2 (builds of the source, before it was published) | The same, with PawnIO 2.2.0 | The automatic tests (863). The setup program over Beta 0.21.1 and over itself, and the uninstaller from Cinder's Settings. The Settings and Tuning pages on the screen. The hardware service with case fan control on, as far as a PC without a sensor chip goes: docs/windows-driver/testing.md, "Results". | Pass. No fan was set: the machine has none. |
| The MSI laptop and the SteamOS PC above, Beta 0.21.2 (the same source) | Same | Installed over Beta 0.21.0 on both; on the laptop also the hardware service updated; on the PC the installed program's `--self-test`. | Pass: settings unchanged on both, and the service read the laptop's processor. No case fan was set on Windows: the laptop's sensor chip isn't one Cinder knows. |
| The MSI laptop above, the published Beta 0.21.2, 2026-12-30 | Same | `--self-test` of the installed program, and the drive health figures it had saved that day beside the NVMe drive's own health log, read by a separate program. | Pass: wear, spare, media errors and the critical flag were equal; total written and hours were slightly lower, as the saved figures were from earlier the same day. The drive's temperature was Windows' own. The Health page itself wasn't looked at. |
| Windows 11 VM and SteamOS PC, the published Beta 0.21.2 files | As above; the PC's real installation was left alone | Checksums; Beta 0.21.1, then 0.21.2 over it (on the PC in a throwaway home folder); `--version` and `--self-test`; on the VM also the portable copy's window and a silent uninstall. | Pass. Not run: the update from inside Cinder, or the hardware service from these files. |
| SteamOS PC and Windows 11 VM above, Beta 0.21.3 (builds of the source, before it was published) | Same | The automatic tests (969 on Linux, 867 on Windows). On the PC also installed over 0.21.2 with its `--self-test`, frame rates in two real Steam games, and the library with two Epic games from Heroic. | Pass: settings unchanged. The laptop wasn't used. |
| Windows 11 VM and SteamOS PC, the published Beta 0.21.3 files, 2026-12-31 | As above; the PC's real installation was left alone | Checksums and the release's signature; 0.21.3 over 0.21.2 (on the PC in a throwaway home folder), `--version` and `--self-test`; on the VM also the portable copy and a silent uninstall. Then the update from inside Cinder: on the VM the published 0.21.2 to 0.21.3, clicked in its window; on the PC 0.21.3's own code, labeled as an older version, which checks the signature. | Pass: settings unchanged, and on the VM the new version opened by itself. Not run: a real Windows PC, or a Windows copy that checks the signature. |
| SteamOS PC, Windows 11 VM and the MSI laptop above, Beta 0.21.4 (builds of the source, before it was published) | Same | The automatic tests (984 on Linux, 884 on Windows). Installed over the version before on the PC and the laptop. On both, by the owner, by hand: the library and its Play button; Roblox (Sober on the PC, the Xbox app's edition on the laptop); on the laptop, Arena in the library and played once. On the VM: the setup program 16 times in a row, most of them over a running Cinder. | Pass: settings unchanged on the laptop, and the owner reports that games start from Play on both. Which launchers were tried wasn't written down. |
| Windows 11 VM and SteamOS PC, the published Beta 0.21.4 files, 2026-12-31 | As above; the PC's real installation was left alone | Checksums and the release's signature; on the VM 0.21.4 over 0.21.3, `--self-test`, the portable copy's window and a silent uninstall; on the PC an install in a throwaway home folder with `--self-test`. Then on the VM the update from inside Cinder, from the published 0.21.3, clicked in its window. | Pass: 0.21.3 accepted the signature, settings unchanged, and the new version opened by itself. Not run: that update on Linux or on a real Windows PC. |
| SteamOS PC, Windows 11 VM and the MSI laptop above, Beta 0.21.5 (builds of the source, before it was published) | Same | The automatic tests (988 for Cinder and 64 for its background service on Linux, 888 on Windows, the Windows ones on GitHub's machines). Installed over 0.21.4 on the PC and the VM. On the PC, by the owner: the overlay with processor and total power in a real Steam game on the desktop; and each of the four overlay levels with a small test program in a hidden session, not in Steam's Game Mode. On the VM, in Cinder's window: the ready-made layouts, a saved profile, the overlay on the screen, and a clock limit switched on and off without applying it. On the laptop only the portable copy's `--self-test`. | Pass: settings unchanged on both. Not run: Steam's Game Mode, or the overlay over a game on Windows. |
| Windows 11 VM, SteamOS PC and the MSI laptop, the published Beta 0.21.5 files, 2027-01-01 | As above; the real installations on the PC and the laptop were left alone | Checksums and the release's signature; on the VM a silent uninstall, 0.21.4, then 0.21.5 over it, and the `--self-test` of the installed and the portable program; on the PC 0.21.5 over 0.21.4 in a throwaway home folder, with `--self-test`; on the laptop the portable copy's `--self-test`. Then on the VM the update from inside Cinder, from the published 0.21.4, clicked in its window. | Pass: 0.21.4 accepted the signature, settings unchanged, and the new version opened by itself. Not run: that update on Linux or on a real Windows PC. |
| SteamOS PC, the MSI laptop, Windows 11 VM and Ubuntu 22.04 VM, Beta 0.22.0 (builds of the source, before it was published) | Same | The automatic tests (996 for Cinder and 64 for its background service on Linux). Installed over the version before on the PC, the laptop and the Ubuntu VM. On the laptop: a silent update, then the setup program's two extras over an older hardware service, and the processor's temperature and power. On the Ubuntu VM: the 12-hour update check, with the clock moved. On the Windows VM, in the windows: the setup program with both extras, with Windows' prompt refused and without a network; an older PawnIO replaced; the overlay's FPS number; removing the service and PawnIO from Settings; the uninstaller's PawnIO question with each answer. | Pass. Not run: a real game, and the setup program's window on a real PC. |
| SteamOS PC, the MSI laptop, Windows 11 VM and Ubuntu 22.04 VM, the published Beta 0.22.0 files, 2027-01-01 | As above | Checksums and the release's signature. Installed on all four; `--self-test` on the PC, the laptop and the Windows VM, there also of the portable copy. On the laptop the processor's readings through the hardware service. Then on the Windows VM the update from inside Cinder, from the published 0.21.5, clicked in its window. | Pass: 0.21.5 accepted the signature, nothing was asked, settings unchanged, and the new version opened by itself. Not run: that update on Linux or on a real Windows PC, and a real game. |
| The SteamOS PC above, reported by its owner on 2026-12-31 | Same | By hand, from the release plan: a graphics tune after a crash (check 2), the tune on its Radeon RX 7900 XTX (3), processor limits (5), and a stress test's temperature limit (6). | The owner reports that all four work. Cinder's own log of 2026-12-27 has a graphics test stopped after 39 s at the hotspot's limit. |
| The MSI laptop above, reported by its owner on 2026-12-31 | Same | By hand: an update from inside Cinder, processor limits, and everyday use (battery, Wi-Fi, sleep, games). | The owner reports that all three work. The log shows the update: the published 0.21.2 to 0.21.3, which opened by itself 6 s later. 0.21.2 doesn't check signatures yet. |
| A second tester's PC, reported on 2026-12-31 | An NVIDIA graphics card and an AMD Ryzen processor; models, system and Cinder version not recorded | Tuning. | Reported to work well. Which settings were tried isn't recorded, and no test report was sent. |
| Windows 11 VM, Beta 0.21.1 (a build of the source, before it was published) | The same virtual machine, with PawnIO and the hardware service | The automatic tests. Then **Uninstall…** in Settings → Troubleshooting, with the setup program run as an ordinary user and as administrator, and the portable copy's row. | Pass: 835 tests. Cinder closed by itself first; the program, its shortcuts, Open at login, the logs and, after Windows' permission prompt, the hardware service were gone; settings, recorded data and PawnIO stayed. Installed as administrator, Windows asked before the uninstaller started, and saying no left everything in place. Not run here: a tuned graphics card, or NVIDIA tuning's background task. |
| The MSI laptop above, Beta 0.21.1 (the same build) | Same | The setup program over Beta 0.21.0 as an ordinary user, the hardware service updated, then **Uninstall…** by its owner, by hand. | Pass: settings unchanged by the update, and the service read the processor. The owner reports that uninstalling works. |
| Windows 11 VM and SteamOS PC, the published Beta 0.21.1 files | As above; the PC's real installation was left alone | Checksums; Beta 0.21.0, then 0.21.1 over it (on the PC in a throwaway home folder); `--version` and `--self-test`; on the VM also the window, then **Uninstall…** without the hardware service. | Pass; settings unchanged by the update, and nothing of the program left after uninstalling. Not run: the update from inside Cinder. |
| The second tester's PC, a test report of Beta 0.21.5, 2027-01-01 | AMD Ryzen 5 5600, NVIDIA GeForce RTX 4060, Gigabyte B550M AORUS PRO-P (ITE IT8688E), Windows 11 Home, PawnIO 2.2.0 | The report, with `--self-test`, the hardware service and the motherboard switch on. | Pass: processor temperature and power, and the board's temperatures, voltages and four fans were read; none was compared with another program. Failed: the graphics card's power (NVIDIA's driver gave none), and a thermal zone counted as limiting for hours when it wasn't. Beta 0.22.0 changes both; not yet run there. |
| A tester's PC: Windows 11 Pro 24H2 (build 26100), Cinder beta.11 | AMD Ryzen 5 5600X, AMD Radeon RX 7800 XT (ASRock), AMD Software 26.12.1 (driver 32.0.32031.5009), Gigabyte B550 board | AMD graphics tuning from Cinder, then a test report (with `--self-test`) | Tuning passed: Cinder found all six controls (power limit, core clock, voltage, memory clock, fan curve, Zero RPM). The tester set power limit +15%, max core clock 2700 MHz, min core clock 590 MHz and max voltage 1100 mV, and the tune applied and is running. The window drew normally on the card (Vulkan, not safe mode); processor usage and clocks, memory and processes read; no CPU temperature or power, as expected on Windows. Failed: the card's own sensors. Cinder couldn't use AMD's sensor library, so it showed only Windows' basic readings (temperature, usage, clocks, fan speed, VRAM), with no hotspot or memory temperature, power or voltage. beta.11 doesn't log why; most likely its check for AMD's ID in that library never matched (see below), and beta.13 fixes that check, not yet run on the card. Also found: the report said tuning was Linux-only (fixed in beta.13). Not reported yet: re-applying at sign-in (beta.11 logs nothing when a tune applies) and whether AMD Software shows the same values. |

## Tested in virtual machines and containers

These ran the real program, but on virtual or simulated hardware: they show that Cinder starts, installs and
reads what's there, not that its readings are right on a real machine of that kind.

| Where | What was run | Result |
|---|---|---|
| Windows 11 Enterprise 26H2 (build 26300), Proxmox VM, 4 virtual cores, no graphics card (Microsoft's software renderer) | The installer GitHub builds (beta.7, on a Windows install without the Visual C++ runtime), installer (normal and silent), updating from beta.6 to beta.7 while open with window state kept, Start menu entries, open at sign-in after a reboot, every page, safe mode, single instance, window size remembered, test report, command-line options, uninstall, portable zip, 100%, 125% and 150% scaling | Pass after fixes in beta.3, beta.6 and beta.7 (End process button, window size, safe-mode shortcut, updating while Cinder runs, uninstall leftovers, GitHub's build needing the Visual C++ runtime). Processor, memory, drives, network and processes read; no GPU, CPU temperature or CPU power, as expected in a VM. |
| Same Windows VM, beta.9 (test builds, then GitHub's build) | Every page; the Network page and a speed test (854 Mbps down, 337 Mbps up, 15 ms ping); Appearance System, Light and Dark while switching Windows' app mode in Settings and through the registry; Report a bug (zip checked for names and addresses); copy and paste with other programs, Greek text included; window sizes down to the minimum; `--self-test`; GitHub's installer: silent install, `--self-test`, the window, silent uninstall (only settings left, as intended) | Pass after fixes: System appearance followed Windows one change late and the title bar could keep the old colors (Cinder now reads Windows' setting itself and sets the title bar again after a change); the addresses shown reordered every few seconds; copies never reached other programs; a word in the bug report's heading was taken for a user name. |
| Same Windows VM, beta.14 (GitHub's build) | Silent install, `--version`, `--self-test` over SSH and on the desktop, Overview, System, Display and Settings pages, Ctrl+Comma; a 1 GB virtual disk (a VHDX file inside Windows) given one NTFS volume: its Format… button, Cinder's warning, then Windows' Format window, closed without pressing Start; a double-click on Format…, and Enter twice from the keyboard; silent uninstall; portable zip `--self-test` | Pass after fixes: a double-click on Format… pressed the dialog's button and went straight to Windows' Format window (its red button now waits a moment); the basic display adapter's refresh read "1 Hz" (now the size alone); `--self-test` printed no display line without a desktop (now "none found"). C: never had a Format… button, and Windows' window opened on the right drive letter. Nothing was formatted. |
| Same Windows VM, beta.15 (GitHub's build, before the review fixes) | `--version`, `--self-test`; the Drives page and Overview's "All drives" link; the System page; a 1 GB virtual disk (a VHDX file inside Windows) with one NTFS volume: its card's Format… button, Cinder's warning, then Windows' Format window, closed with Esc without pressing Start | Pass: C: says "Can't be formatted: Windows runs from it" and has no button; the System page has no Format… buttons; the virtual disk's card has Format…, the warning's red button waits a moment, and Windows' window opened on that disk's letter (F:). Nothing was formatted. Not run: an empty DVD drive (the VM's drives hold ISOs) and a real second drive. |
| Same Windows VM, beta.16 (the published release files) | Checksums, silent install (now with `ChangesAssociations`), `--version`, `--self-test` over SSH, the window on the desktop, Ctrl+8, silent uninstall, portable zip `--version` and `--self-test` | Pass: install took 4 s with no restart prompt; the sidebar shows Monitor (Overview, Performance, Processes, Sensors, Network) and Hardware (System, Display, Drives) with Settings at the bottom, and no Tools section (no tunable GPU, Game overlay hidden); Ctrl+8 opened Drives once the window had focus. Not checked: whether Explorer swaps a cached old icon after an upgrade (the VM had no earlier version installed). |
| Same Windows VM, beta.17 (the published release files) | Checksums, silent install, `--version`, `--self-test` over SSH, the window on the desktop, silent uninstall, portable zip `--version` and `--self-test` | Pass: install took 4 s; the window opened on Overview. Not checked: the crash hold, which needs an AMD card with ADLX (the VM has no graphics card). |
| Same Windows VM, beta.18 (the published release files) | Checksums, silent install, `--self-test`, the System page on the desktop, NVIDIA tuning's background task set up from the installed copy, silent uninstall (which removes that task), portable zip `--self-test` | Pass. Not checked: anything on an NVIDIA card, or a drive's PCIe link (the VM has neither an NVIDIA card nor an NVMe drive). |
| Same Windows VM, Beta 0.19.0 (the published release files) | Checksums, silent install of 3.0.0-beta.18 and then 0.19.0 over it (one entry left, showing 0.19.0), `--version`, `--self-test`, the window on the desktop, silent uninstall, portable zip `--version` and `--self-test`; the event-log question the crash hold asks, run by hand | Pass. Not checked: anything on a graphics card (the VM has none), NVIDIA tuning's background task with this version, or the crash hold after a real crash. |
| Same Windows VM, Beta 0.19.1 (the published release files) | Checksums, silent install of 0.19.0 and then 0.19.1 over it (one entry left, showing 0.19.1), `--version`, `--self-test`, portable zip, silent uninstall. The new game overlay over the desktop: it shows what the page's preview shows, the switch and Alt+Shift+F9 hide and show it, a new position and layout apply at once and survive a restart, and a click goes through it to the window below. | The overlay over a real game; a PC with a graphics card, more than one screen or display scaling. |
| Same Windows VM, Beta 0.19.2 | The published files: checksums, silent install of 0.19.1 and then 0.19.2 over it, `--version`, `--self-test`, portable zip, the window, silent uninstall. A build of the same source (MinGW, not the published one): **Allow FPS…** through Windows' permission prompt, FPS (63–64 on a 64 Hz screen), frame time and graph for Cinder's own Direct3D 12 window after a restart, under a non-administrator sign-in; the frame counter stopping when Cinder closes and restarting after being stopped from outside; **Check for updates** in Settings. | FPS with a real game, Vulkan, OpenGL, Direct3D 9 and Microsoft Store games; the "newer release found" button on screen. |
| Same Windows VM, Beta 0.20.0 (a MinGW build of the source, not the published one, run from a folder without installing) | `--version`, `--self-test`; the window: Overview, Thermal history, Tuning → Processor and Stress test. A 1-minute all-core processor test from **Start…** through the warning to the saved result. The graphics test's own program, allowed onto the software renderer for the test, started through a pipe as Cinder does, and by hand (refused). A maximum clock of 2000 MHz applied from the Tuning page, then the uninstaller's restore step run by hand. | Pass. Thermal history says "Not reported" for both parts, with reasons. The stress page and the warning both say Cinder can't stop the test for heat; the test held 100% usage, ended by itself after 60 s, usage dropped at once and the result was saved with "not reported" where the VM has no readings. The graphics window drew its pattern with Direct3D 12, counted passes and closed cleanly. Windows' power plan showed 2000 MHz for plugged in and battery after Apply and its own values after the restore, with Cinder's note of them emptied. Not checked: anything needing a graphics card, a real processor (a VM's clock doesn't follow the limit), P-cores and E-cores, the installer's own uninstall step, and the variable refresh card (the VM has no monitor data). |
| Same Windows VM, Beta 0.20.0's health, drive and game features (MinGW builds of the source, not the published one, run from a folder without installing, never as administrator, under an account that is an administrator's, so not under a standard account; one virtual SATA disk, no NVMe drive, no graphics card) | The whole Windows unit-test suite; `--version`, `--self-test`; the small real benchmark check from TESTING.md; the Windows requests Cinder makes, tried by hand with the same rights. Then every new page in the window, twice: on the code before the review fixes and again on the merged code after them. Health and **Refresh**. Drives → Activity during a copy loop, the saved month file, closing with the window's X, recording switched off and on, and once left open for about eight hours. Drives → Benchmark: the smallest run from **Start…** through the confirmation, **Stop** in the middle, Cinder ended from outside in the middle, too little free space (also with the drive filled while the confirmation was open), two runs compared, and a stress test tried during a benchmark and a benchmark during a stress test. Games → Library with no launcher, then with a made-up Steam library (a registry entry and its files) and a made-up Epic Games install record, both made while Cinder ran; Add game by a typed path and from the running programs, rename, hide, show, remove, each across a restart. Games → Sessions with a made-up game (a console program that draws nothing): a session from start to end, Cinder killed in the middle, Cinder closed in the middle, two sessions compared, one deleted, a game's history and all sessions cleared. Each switch under Settings → History and recording, without a restart. A support report made with the Settings button and every file Cinder keeps, searched for the disk's serial number, the user's and computer's names, the profile path and the names of games and programs. | Pass after fixes. Unit tests: all passed, without the developer checks in TESTING.md, which run only by name. No request was refused for lack of rights: opening the drive for queries, its power state, its description, the temperature query, the SMART verdict and attributes, the disk counters, the PhysicalDisk performance counters and the event-log question for memory errors. Found and fixed here: the SMART table showed a temperature attribute as a number in the hundreds of millions (now "31 °C"); the Temperature card said "Not reported" beside it (it now shows the attribute's, marked "when read"); on a 1280×800 screen the sidebar no longer drew its status line; the comparison said "1 runs"; Add game listed two games of one name alike; and an empty part of the last hour said Cinder took no readings then, when an earlier start of Cinder had. Health: verdict Good, SMART verdict passing, 7 attributes, bad sectors 0; lifetime used, power-on time, total read and written and both temperature limits "Not reported", nothing unavailable shown as 0; "Fails at" a dash, with the note that Windows shows those limits only to administrators; Windows' own temperature query answered without a reading. Memory: the VM's firmware claims error-correcting memory, the event log held no corrected errors, and uncorrected ones read "Not counted". Activity: speed, operations, response time, time busy and operations waiting all reported; the Totals row equalled the sum of the saved file's minutes; the copying program was named; closing wrote the unfinished minute within two seconds; 909 saved lines, none damaged; the eight hours gave 482 minutes without a gap. Benchmark: a run took 44 s; sequential read 781 and 799 MB/s, sequential write 1,198 and 1,352 MB/s (ended at its write limit), random read 3,490 and 5,294 requests a second; no test marked "Not verified" or "Cached"; the temporary file was gone after a normal end, after Stop and at once after the kill, with its note removed at the next start; too little space was refused both before Start and at the last moment, leaving nothing. Library: "No games found" and four launchers "Not found on this PC" at first; then Steam with 2 games (a tool and a Proton entry left out) and Epic Games with 1, within about 75 seconds and without Rescan; every choice kept across a restart. Sessions: the game was under Playing now within about 20 seconds; a 90-second game gave one session of 90 s with 91 samples; the kill left a session marked cut short, 29 seconds short, and the game still running got a new one; frame rates read "Not recorded" with the reason that the frame counter ran but saw no frames from this game; the frame counter stopped within 8 seconds of its switch going off. The report and the log held none of the names searched for, and no history, session or library file. Not possible there: an NVMe drive's health; a temperature and its limits from Windows; real frame rates, and the FPS permission prompt (the account already had it); any graphics card figure; the Xbox app (its folder can't be made without administrator rights) and GOG Galaxy, both only seen as "Not found on this PC"; a second, USB or spinning drive, so no drive picker, no drive plugged in and no Format… refused during a benchmark; covers; a real memory error; a health alert; a month change or old history being removed; a test marked "Not verified" or "Cached". The changes made after the second run (see the Linux PC's row) were only compiled for Windows. |
| Same Windows VM, Beta 0.20.0's updates (a MinGW build of the source labeled 0.19.0, not the published one, without administrator rights) | The Windows unit-test suite. In the window: the notice after a start, **View update**, **Download and install**, **Restart and update**, to the published 0.19.2, once as a copy installed with the setup program and once as a portable copy in a folder with a space and an accent in its name. By hand: a setup program changed after it was checked, and one that fails. A start with GitHub out of reach. | Pass. Cinder closed, was replaced by exactly the published program and opened again. Settings and saved data unchanged; "Open at login" and the desktop icon, switched off since the installation, stayed off. The changed setup program wasn't run, and after both failures the old version opened again. Without GitHub, Cinder started as usual and said nothing. |
| Same Windows VM, Beta 0.20.0 pre-release 1 (the published files) | The setup program over Beta 0.19.2, `--version`, `--self-test`, the window and its update check, the portable zip's `--self-test`, uninstall | Pass. Settings kept; it says it's the latest version while Beta 0.19.2 is the newest finished one. |
| Same Windows VM, Beta 0.20.0 pre-release 2 (MinGW test builds of the source, before it was published) | The whole Windows unit-test suite, in a throwaway home folder; it includes AMD's and NVIDIA's tuning against stand-ins for their drivers. By hand on the desktop, with an earlier state of the same source and without administrator rights: a web link like the one **Open GitHub issue** makes, **Open at login** while Windows' startup list has Cinder disabled, and an event log that can't be read. The setup program, built from this source with Inno Setup: over the running pre-release 1, back to that and forward again, uninstalled while Cinder ran, and installed without any settings. In the window of an installed copy labeled 0.19.0: **View update**, **Download and install**, **Restart and update**, once with a byte added to the downloaded setup program. The developer checks in TESTING.md that work there: the drive benchmark on the VM's virtual drive (64 MiB file, NTFS), one stopped during a write test and one killed during a read test; the network speed test; the processor load for 5 seconds on one core and on all, then a 12-second test; **Open at login** on and off. | Pass. Unit tests: all passed, without the developer checks in TESTING.md, which run only by name. The link opened in Edge (before, Windows opened the Documents folder instead); Open at login showed off and could be switched on again; the closed event log was recognized. Setup program: Cinder was closed first, settings and the login entry stayed, the self-test passed, and uninstalling left only settings. Update: 0.19.2 was offered (not the newer pre-release) and installed, and Cinder opened again by itself with its settings; the altered setup program wasn't run, Cinder said why and opened again as it was. Benchmark: eight tests in 13.5 s, and nothing left behind after a normal end, the Stop or the kill. Not checked: the uninstaller with tuning in use; the drive benchmark on a real drive under Windows; anything on a graphics card. |
| Same Windows VM, Beta 0.20.0 pre-release 2 (the published files) | Checksums, the setup program over pre-release 1 and on its own, `--version`, `--self-test`, the start of the window, the portable zip's `--self-test`, uninstall | Pass. Settings kept, and nothing left behind after uninstalling. |
| Linux container without a graphics card, Beta 0.20.0 pre-release 3 (the published files) | Checksums, `--version`, `--self-test`, `install.sh` in a throwaway home. Of the source: all automatic tests, here and by GitHub on Linux and Windows, and pictures of Overview with made-up graphics card readings, drawn offscreen | Pass. Not run: its window on a real desktop, a real graphics card, and the setup program. |
| Ubuntu 22.04 VM (GNOME, polkit 0.105, encrypted home, stand-in power limits, clocks and fan header), Beta 0.20.0 pre-release 4 (the published files) | Checksum, `--version`, `--self-test`, `install.sh` over Beta 0.19.2 with a tune in force. **Stock settings** and **Apply** before **Set up…**, with the password prompt canceled. With a build of the same source: **Set up…**, and **Apply** with the password check passed | Pass. One prompt, not two; the settings are said to be saved but not applied, and stock limits not known. After **Set up…** the stock limits came back and a new limit applied. Not run: real hardware. |
| Same Windows VM, Beta 0.20.0 pre-release 4 (the published files) | Checksums, the setup program over pre-release 3, `--version`, `--self-test`, the start of the window, the portable zip's `--self-test`, uninstall | Pass. Settings kept, and nothing left behind after uninstalling. |
| Same Windows VM, Beta 0.20.0 (the published files) | Checksums, the setup program over pre-release 4, `--version`, `--self-test`, the portable zip's `--self-test`, uninstall. The update from the published pre-release 4 in its window: **Check for updates**, **Download and install**, **Restart and update**. With a build of the keybinds before the release: the game overlay's keybind changed in Settings, then the old and the new keys pressed with File Explorer in front | Pass. Cinder opened again by itself as 0.20.0 with its settings, and nothing was left behind after uninstalling. The old keys did nothing any more, the new ones hid and showed the overlay. Not run: a real game. |
| Same Ubuntu 22.04 VM, Beta 0.20.0 (the published files) | Checksum, `--version`, `--self-test`, `install.sh` over Beta 0.19.2's background service. The update from the published pre-release 3 in its window, opened from the app menu | Pass. The notice appeared at the start, Cinder opened again by itself as 0.20.0, and the tune, the fan speed and "Open at login" stayed. |
| Debian 12, Ubuntu 24.04, Fedora 45, Arch, openSUSE Tumbleweed, AlmaLinux 9.9 (containers, Xvfb, Mesa llvmpipe) | `--self-test`, install from the tarball, window open for 15 s in normal and safe mode, uninstall | Pass. |
| Debian 11 (container) | `install.sh` | Refuses with "Cinder needs a newer Linux: glibc 2.34 or later", as intended. |
| Background-service Setup script, with system commands stubbed (containers) | Ubuntu 22.04 with polkit 0.105, no systemd, Debian with `update-grub` working and failing, no AMD card | Pass: installs, refuses cleanly without systemd, never aborts on a boot-loader failure, and uninstalls everything. No real boot loader was changed. That was an earlier version of the script: it has changed since and hasn't been run this way again. |
| Simulated sensor files (fake `/sys`) | Ryzen desktop (k10temp), Ryzen laptop with integrated graphics and battery, Ryzen AI 300, Intel graphics (i915 and xe), NVIDIA with a stand-in NVML library, a virtual machine, a laptop with two graphics cards; since pre-release 2 also older Radeon cards' tuning files, a graphics card that is asleep, PCs with two processors, eMMC and multipath NVMe drives | Pass: names, temperatures, power and the integrated/discrete split come out right. Real drivers may still differ. |

## Where beta.14's new readings come from

| | Linux | Windows |
|---|---|---|
| Display page and System → Displays | The kernel's DRM files: which ports have a monitor, and each one's EDID. On KDE Plasma (Wayland), KWin's output devices add the current mode, scale, HDR on or off and the variable refresh setting; other Wayland desktops give the current mode only. Since Beta 0.20.0 the Display page also opens `/dev/dri/cardN` read-only for a moment to read each output's variable refresh properties; nothing else in Cinder opens it. No bits per color or color format. | Windows' active display paths (QueryDisplayConfig): current mode, port, HDR on or off, bits per color and color format; the EDID from that monitor's own registry key. No scale; the variable refresh setting only with an NVIDIA or AMD card, from its driver. |
| Drive temperature | The drive's hwmon sensor: NVMe always, SATA only with the `drivetemp` module loaded. Nothing for spinning drives (`queue/rotational`). Read on every 10th reading pass (every 10 s at the default update rate). | Windows' storage temperature query (StorageDeviceTemperatureProperty), opened for queries only. Nothing for spinning drives (seek penalty). Read on every 10th reading pass, as on Linux. |
| Network adapter details | Link speed from the kernel (wired) or the current Wi-Fi rate (wireless extensions); the adapter's name from udev's hardware database. | Wi-Fi or wired, link speed, router and the adapter's name from GetAdaptersAddresses. |
| Formatting a drive | UDisks2 over D-Bus (busctl), with polkit asking for a password when the system wants one: erase the whole drive, then one exFAT or ext4 partition. Cinder never runs as root here. | Windows' own Format window (SHFormatDrive) for the drive's one letter, after checking it's still the same drive. |

Monitor serial numbers, and KWin's model name when it is the serial, are never kept, shown, copied or reported.

## Beta 0.20.0's health, drive and game features

What each one reads, and where it has run. None of them needs root or administrator rights or asks for them, with one
exception: frame rates in game sessions on Windows need the one-time FPS permission, which Windows asks an
administrator to approve. On Windows all of it has run, but nearly all of it only on the test VM: never run as administrator, one
virtual SATA disk, no NVMe drive and no graphics card. What ran on a real laptop says so. **On the VM** below means that, and each cell says what it left out.

| | Linux | Windows |
|---|---|---|
| Drive health | The system's UDisks2 service over D-Bus (`busctl`): an NVMe drive's health log (UDisks2 2.10 or newer), a SATA drive's SMART verdict and attributes. Cinder reads what UDisks2 already holds and never asks it for a new measurement. Without UDisks2: temperature, its limits and the too-hot alarm from the kernel's sensor. Tested on three NVMe drives: every field equal to UDisks2's and the kernel sensor's own. SATA and USB drives and the path without UDisks2: made-up data only. | Drives opened for queries only: an NVMe drive's health log, other drives' own verdict and SMART attributes, and the temperature limits. A spinning hard drive only when Cinder starts, when it is plugged in and on Refresh, while awake. A drive other than NVMe that Windows gives no temperature for shows the one in its own SMART attributes (194, else 190), as it was when its health was read. On the VM: the virtual SATA disk's verdict, attributes and that temperature, with no request refused. On one laptop's NVMe drive: the health log and the temperature. Not tested: temperature limits from Windows, a spinning or USB drive, a real SATA drive. |
| Memory errors | The kernel's EDAC counters, which need error-correcting (ECC) memory and its driver. Tested only as "Not reported on this PC" (the PC has no ECC memory); counts from made-up files only. | The firmware's tables say whether the memory is ECC; corrected errors come from Windows' event log (WHEA-Logger event 47). Errors that couldn't be corrected aren't counted: Windows stops the PC instead. On the VM: its firmware claims ECC memory, and the event log was asked without administrator rights and held no errors. A real corrected error, and a PC without ECC: unit tests only. |
| Drive benchmark | A temporary file on a mounted filesystem, read and written past the cache and checked against the drive's counters in `/sys/block`. Tested: small runs on ext4 on an NVMe drive, a Stop, a killed run and the sweep for a file left behind. Btrfs, LUKS, LVM and RAID, USB drives, FAT, exFAT and NTFS: made-up data only. | A temporary file opened without buffering and deleted by Windows when closed, checked against Windows' disk counters. Since pre-release 2 its writes use the drive's own cache, as on Linux. On the VM (NTFS on the system disk): whole runs, a Stop, a killed Cinder and too little space before that change, and a small run, a Stop and a kill since; Windows gave the counters without administrator rights, so every test was checked. On one laptop's NVMe drive (the engine's own tests, without the page): a small run with every test checked and none cached, a Stop, a killed run and too little space; nothing was left behind. Not tested: beside CrystalDiskMark, a second drive (the "Cinder benchmark" folder), USB, a test marked "Cached" or "Not verified". |
| Drive activity | Each drive's `stat` file in `/sys/block`: bytes, operations, response time, busy time and queue. Tested: three NVMe drives, equal to the kernel's own counters over the same seconds, live and in the saved file. | Windows' PhysicalDisk performance counters, and its disk counters for the byte totals. On the VM: every figure reported for its one disk, and the totals equal to the saved file's. Not tested: a real drive, more than one drive, a spinning drive. |
| Drive activity per program | `/proc/<pid>/io`: bytes that reached a drive, for your own programs only. Not by drive. Tested: read on the PC, where the program behind a known load was listed and saved. | Windows' per-program I/O counters: everything a program reads and writes (files, network and devices). Not by drive. On the VM: the program doing a copy was named. |
| Game library: Steam | The client's library folder list, each game's record, its index of what is a game, and the covers it cached; the system package's, Flatpak's and Snap's folders. Tested: a read-only scan of the PC's own Steam (16 games), equal to a separate reading of Steam's files. Flatpak, Snap and older file formats: made-up data only. | The same files, found through Steam's registry entry. On the VM: a made-up library and registry entry (2 games listed, a tool and a Proton entry left out). Not tested: a real Steam install, covers. |
| Game library: Epic Games, GOG Galaxy, Xbox app | Not read on Linux (see Heroic and Legendary). | Epic's install records (the old launcher's manifests, and the rebuilt launcher's list of installs and its catalog), GOG's registry entries and each game's own info file, the Xbox app's games folder on each drive. On the VM: a made-up Epic install record of the old launcher (1 game listed); GOG Galaxy and the Xbox app only as "Not found on this PC". The rebuilt Epic Games launcher (0.139): its files were looked at on one real PC with one game installed, and the reader was written to them and tested with made-up copies of that shape; Cinder itself has not yet run on that PC. Not tested: a real install read by Cinder for any of the three; an Epic game removed or moved in the rebuilt launcher. |
| Game library: Epic Games covers | Heroic's own copies, which it saves with the shortcut it makes for a game; none are downloaded. | The rebuilt launcher's own copy of a cover where it has one (shown for one game on the one real PC). Any other cover is downloaded from Epic's server once per start, behind a switch. Made-up data and a stand-in for the server only: Cinder's download has not yet run on a real PC (asked by hand with the same curl options, Epic's server answered with one cover and no redirect). The old launcher's cover catalog (`catcache.bin`) is read as other projects describe it and has not been checked against a real file; if it differs, those games show their names. |
| Game library: Heroic, Legendary | Legendary's and Heroic's lists of installed Epic and GOG games; Heroic's Amazon games aren't read. Two Epic games in Heroic's Flatpak on the PC were read, with their covers, and one was recorded as a session. GOG games and Legendary: made-up data only. | Not read. |
| Game library: Roblox | Sober, installed as a Flatpak for the whole system or one account. On the PC: its real install found, and a game in it recorded as a session. No frame rates. | The player in Roblox's own folder, the Microsoft Store edition's, and the usual folders of Bloxstrap, Fishstrap, Froststrap and Voidstrap; it counts as running only while it has a window. The Xbox app's edition is found as an Xbox game: played on one real PC. On the VM: a stand-in program under Roblox's name. Not tested: Roblox's own installer, or any of those launchers. |
| Game library: Battlestate Games launcher | Not read. | The uninstall entries it writes for Escape from Tarkov and Arena; its settings file isn't read, as it holds the account's sign-in. Arena's real install was found on one real PC. On the VM: a session with a made-up entry and a stand-in program. Arena was also played on that PC, and its session was recorded with frame rates. Not tested: Tarkov itself. |
| Game library: Minecraft launcher | Java Edition, from the launcher's packages or its Flatpak: found by its folders, and played while the launcher's own Java runs. No frame rates. On the PC: stand-in programs inside the real Flatpak. The owner reports that the real game works; how it was installed wasn't written down. | Java Edition, from the Microsoft Store's launcher or the older installer in its usual folder. On the VM: stand-in programs. The owner reports that the real game works. Minecraft for Windows, Dungeons and Legends are read as Xbox app games, not tested. |
| Game library: others | Not read: Lutris, Bottles, itch, and Amazon games or games added by hand in Heroic. Add them with Add game. | Not read: Heroic, Legendary, the EA app, Ubisoft Connect, Battle.net, Rockstar Games, Riot, Amazon Games, itch. Add them with Add game. |
| Game sessions | The user's running programs from `/proc`, matched to the library by Steam's launch line or by where the program is installed; Windows games under Wine or Proton by the path they were started with. Tested: the program list read on the PC, and a stand-in program started the way Steam starts a game, detected from start to end. A real game, and any Proton game: made-up `/proc` only. | The running programs of your account with their paths, matched by where the program is installed. On the VM: a made-up game (a console program) detected from start to end, cut short by a killed Cinder, switched off in Settings. Not tested: a real game, one that starts through a launcher or an anti-cheat program. |
| Frame rates in game sessions | After a one-time setup: from the log of Steam's overlay for games Steam starts. Other launchers' games aren't counted: that would take a program loaded into the game. Tested on the PC with a small Direct3D 11 program through Proton 11 (838 of its 839 frames read). Two real Steam games on the PC have frame rates in their sessions, one of them 102,101 frames at 120 FPS on average; they weren't compared with another counter. Not tested: Game Mode, generated frames (lsfg-vk). | From Windows' own record of every frame (the overlay's counter). Windows asks for permission once (a right for this account on the few records Cinder reads), and it counts at once. On the VM: the frame counter started and stopped with the sessions and with its switch in Settings, and a program that draws nothing got "Not recorded" with the reason. Not tested: real frame rates in a session, the permission asked for from the Sessions tab. |

## Beta 0.21.0 pre-release 1's hardware readings on Windows

New in this pre-release, and optional: they need the PawnIO driver, from pawnio.eu or Cinder's setup program (since Beta 0.22.0), and
Cinder's hardware service, set up in Settings → Hardware sensors. **Two real PCs have run
them: an Intel laptop (processor readings) and a tester's AMD desktop (processor readings and one motherboard chip).** Everything else is checked against simulated hardware only (made-up
processor registers, a simulated sensor chip), and the part that talks to Windows and to PawnIO is compiled for
Windows and not run by any automatic test. [docs/windows-driver/support.md](docs/windows-driver/support.md) has the
exact lists, [docs/windows-driver/testing.md](docs/windows-driver/testing.md) the checks for a real PC and what was
run.

| Reading on Windows | On which hardware | State |
|---|---|---|
| Processor temperature, each core's temperature, the processor's temperature limit | Intel family 6 (Core and its relatives) that gives its limit | Run on one laptop (Core i7-12800HX); written and not run for other models; testers wanted |
| Processor power | Intel family 6, except six Atom models | Run on one laptop (Core i7-12800HX); written and not run for other models; testers wanted |
| The processor's power limits (PL1, PL2, each switched on or off, time window, locked), shown and not changed | The same | Run on one laptop (Core i7-12800HX); written and not run for other models; testers wanted |
| What is holding the processor back | Intel family 6 with a package sensor: heat or a power limit. Skylake to Arrow Lake desktop and laptop models: also the regulator's current | Run on one laptop (Core i7-12800HX); written and not run for other models; testers wanted |
| Voltage each core requests (not a measured voltage) | Intel Sandy Bridge to Broadwell, and Skylake to Arrow Lake desktop and laptop models | Run on one laptop (Core i7-12800HX); written and not run for other models; testers wanted |
| Processor temperature | AMD families 17h, 19h and 1Ah (Ryzen, Threadripper, EPYC from Zen to Zen 5) | Run on one tester's desktop (Ryzen 5 5600), not compared with another program; written and not run for other models; testers wanted |
| Core complex die temperatures, read by the service; the app shows only the hottest of them, as "hottest die" | The AMD models listed in support.md | Run on one tester's desktop (Ryzen 5 5600), not compared with another program; written and not run for other models; testers wanted |
| Processor power | AMD processors of those families that report energy counters | Run on one tester's desktop (Ryzen 5 5600), not compared with another program; written and not run for other models; testers wanted |
| Case fan speeds, board temperatures and, since Beta 0.21.0 itself, voltages (experimental, off by default) | Boards with a Nuvoton NCT6791D, NCT6792D, NCT6793D, NCT6795D, NCT6796D, NCT6797D, NCT6798D or NCT6799D, or an ITE IT8620E, IT8628E, IT8686E, IT8688E or IT8689E, as the first sensor chip | One chip, an IT8688E, read on one tester's desktop, not compared with another program; the others written and not run; testers wanted |
| Case fan control (beta, off by default, since Beta 0.21.2) | Boards with one of those Nuvoton chips; ITE chips are only read | Written, not yet run on real hardware; testers wanted |
| The hardware service itself: set-up, update and removal through Windows' permission prompt, starting with Cinder and stopping after it, removal by the uninstaller | Any Windows PC with PawnIO 2.2.0 or newer | Set up, updated and started with Cinder on one laptop; removing it only in a virtual machine: docs/windows-driver/testing.md, "Results"; testers wanted |
| PawnIO loading with Memory Integrity on | | It loaded in the one virtual machine it was tried in (Windows 11, Secure Boot on); not known beyond that. Cinder needs no Windows protection off and never asks for it |

Not read on Windows, with or without the service: AMD core voltage, power limits and limit reasons; Intel
families other than 6 and AMD families before 17h; any other sensor chip, a board's second chip, fans on a laptop's
embedded controller. Nothing is set but case fan speeds, once case fan control is on: no power limit, no voltage.

## Beta 0.21.0's new parts

What each one can and can't do, and where it was checked. Three words, used strictly: **real hardware** means it ran
on the SteamOS PC or the MSI laptop in the first table, one of each; **simulated** means made-up readings, logs or
sessions in an automatic test; **not checked** means neither. The new pages have been used in Cinder's own window on a
Windows 11 virtual machine (no battery, graphics card or motherboard sensors), and not yet by hand on a real PC.

| | Linux | Windows |
|---|---|---|
| Motherboard temperatures, voltages and fans | Every chip in the table below whose driver is loaded (Cinder's setup only loads `nct6775`). Any fan can be renamed. Real hardware: the NCT6798D on one ASUS board. Simulated: every other chip. | 13 chips, the first chip only, with PawnIO, the hardware service and the motherboard switch (experimental, off by default). Not the ASUS embedded controller or a maker's firmware interface. Real hardware: an IT8688E on one tester's Gigabyte board, not compared with another program. Simulated: the other 12. |
| Names of the voltages | Those the chip wires inside itself, and those of the boards in the second table below. Everything else is "Voltage N" at the chip's pin. No board's names were checked against a meter. | The same record. Simulated only. |
| Crashes and errors | Systemd's journal, through `journalctl`: kernel messages, restarts and (with systemd-coredump) program crashes; the kernel's crash dumps, which usually only root may read. Needs an account in `systemd-journal`, `adm` or `wheel`; otherwise only that account's own program crashes. An unexpected shutdown can only be told when the journal keeps earlier starts. Real hardware: program crashes only. Simulated: kernel panics, processor, memory and PCIe errors, graphics resets, drive errors, unclean shutdowns, a closed journal. | The System and Application logs, through `wevtutil`, without administrator rights. Crash dump files need an administrator and aren't opened. At most 200 to 500 events of a kind for each reading; the page says when there were more. Real hardware: program crashes and firmware speed limits. Virtual machine: a real blue screen (0xEF, caused on purpose) with Cinder's readings from before it, and real drive errors (disk 51 and 153). Simulated: hardware errors (WHEA), graphics resets, a refused log. |
| What was recorded before a crash | From the sensor log. Real hardware: the log written, closed and read back, for about a minute. Simulated: everything about a real crash. | The same on both counts. |
| Battery | `/sys/class/power_supply`; batteries that count current are shown in Ah. Simulated only: no Linux laptop has run it. | The battery driver's own queries, without administrator rights. Real hardware: one laptop, plugged in and not charging. Simulated: charging, discharging, time left, two batteries, one taken out, a refused read. |
| Performance over time | Clocks, temperatures, power, fans, throttling, memory and drive times, and frame rates once they are set up. Real hardware: the PC's own saved sessions were read, too few to compare. Simulated: every finding. | The same, with average FPS and 1% and 0.1% lows. Simulated only; no game was played with this version. |
| Connection details | Everything, the driver's name included; the DNS servers are the whole PC's, not one adapter's. Real hardware: wired. Simulated: Wi-Fi. | No driver name; DNS servers by adapter. A Wi-Fi's name, band and signal need Windows' location access. Real hardware: wired. Simulated: Wi-Fi. |
| Latency | A ping, and where a target never answers those, a TCP connection to port 443, 80 or 53. Real hardware: the router and this PC, for 12 seconds. Simulated: the 24-hour and 7-day views, deleting after 30 days, a sleep, every notification. | The same, checked the same way. A closed TCP port looks like no answer, because Windows keeps trying for longer than Cinder waits. |
| Errors and events | Errors, drops, TCP resets and packets sent again, and how often an adapter connected. Real hardware: the counters. Simulated: a disconnection, an adapter that goes, a changed link speed. | The same without how often an adapter connected, which Windows doesn't report. Checked the same way. |
| Traffic for each program | Your own programs' TCP only. Not UDP (most games, voice, some browser traffic), other accounts' or the system's programs, or connections that open and close between two looks 2 seconds apart. Real hardware: one download, right to within a byte. | TCP and UDP. Needs the FPS counter's permission or an administrator; otherwise only the number of connections. A second or two late, so a program that ended by then is missed. Real hardware: the same download, right to within a byte. Simulated: records coming faster than Windows can report them. |
| Tuning's and the Stress test page's new layout | Drawn from made-up data at 760 to 2560 px on the SteamOS PC's graphics card; not used by hand in a real window. | Drawn the same way, in software and without the NVIDIA sliders, on the MSI laptop; opened in Cinder's own window on the Windows virtual machine. |

**Sensor chips.** "Read on a real board" is one board, the ASUS TUF GAMING Z690-PLUS WIFI D4. On Linux a chip needs its
driver loaded. Linux's own `it87` driver doesn't know the IT8688E; the version kept outside Linux does. Fan speeds are
only ever set on NCT67xx chips: on Linux and, since Beta 0.21.2, on Windows (beta, not yet run on a real board).

| Chip | Linux driver | Linux | Windows |
|---|---|---|---|
| Nuvoton NCT5525D | nct6775 | simulated readings only | not supported |
| Nuvoton NCT6106D | nct6775 | simulated readings only | not supported |
| Nuvoton NCT6116D | nct6775 | simulated readings only | not supported |
| Nuvoton NCT6126D | nct6775 | simulated readings only | not supported |
| Nuvoton NCT6775F | nct6775 | simulated readings only | not supported |
| Nuvoton NCT6776F | nct6775 | simulated readings only | not supported |
| Nuvoton NCT6779D | nct6775 | simulated readings only | not supported |
| Nuvoton NCT6791D | nct6775 | simulated readings only | simulated chip only |
| Nuvoton NCT6792D | nct6775 | simulated readings only | simulated chip only |
| Nuvoton NCT6793D | nct6775 | simulated readings only | simulated chip only |
| Nuvoton NCT6795D | nct6775 | simulated readings only | simulated chip only |
| Nuvoton NCT6796D | nct6775 | simulated readings only | simulated chip only |
| Nuvoton NCT6797D | nct6775 | simulated readings only | simulated chip only |
| Nuvoton NCT6798D | nct6775 | read on a real board | simulated chip only |
| Nuvoton NCT6799D | nct6775 | simulated readings only | simulated chip only |
| Nuvoton NCT6683D | nct6683 | simulated readings only | not supported |
| Nuvoton NCT6686D | nct6683 | simulated readings only | not supported |
| Nuvoton NCT6687D | nct6683 | simulated readings only | not supported |
| ITE IT8603E | it87 | simulated readings only | not supported |
| ITE IT8607E | it87 | simulated readings only | not supported |
| ITE IT8613E | it87 | simulated readings only | not supported |
| ITE IT8620E | it87 | simulated readings only | simulated chip only |
| ITE IT8622E | it87 | simulated readings only | not supported |
| ITE IT8628E | it87 | simulated readings only | simulated chip only |
| ITE IT8686E | it87 | simulated readings only | simulated chip only |
| ITE IT8688E | it87 | simulated readings only | read on one tester's board |
| ITE IT8689E | it87 | simulated readings only | simulated chip only |
| ITE IT8712F | it87 | simulated readings only | not supported |
| ITE IT8716F | it87 | simulated readings only | not supported |
| ITE IT8718F | it87 | simulated readings only | not supported |
| ITE IT8720F | it87 | simulated readings only | not supported |
| ITE IT8721F | it87 | simulated readings only | not supported |
| ITE IT8728F | it87 | simulated readings only | not supported |
| ITE IT8732F | it87 | simulated readings only | not supported |
| ITE IT8771E | it87 | simulated readings only | not supported |
| ITE IT8772E | it87 | simulated readings only | not supported |
| ITE IT8781F | it87 | simulated readings only | not supported |
| ITE IT8782F | it87 | simulated readings only | not supported |
| ITE IT8783E/F | it87 | simulated readings only | not supported |
| ITE IT8786E | it87 | simulated readings only | not supported |
| ITE IT8790E | it87 | simulated readings only | not supported |
| ITE IT8792E | it87 | simulated readings only | not supported |
| ITE IT87952E | it87 | simulated readings only | not supported |
| ITE IT8705F | it87 | simulated readings only | not supported |
| ASUS embedded controller | asus-ec-sensors | simulated readings only | not supported |
| ASUS firmware sensors | asus_wmi_sensors | simulated readings only | not supported |
| Gigabyte firmware sensors | gigabyte-wmi | simulated readings only | not supported |

**Boards whose voltages and temperatures have names.** Facts from public lists (LibreHardwareMonitor at commit d907029,
with the line; lm-sensors at commit cb9a02a, with the file). None was checked against a meter. "in4 ×12" means that
input 4 is what Cinder multiplies by 12. A board must match its name in full, so a close relative that isn't listed
gets no names. The first row is the SteamOS PC's own board, which no list has: its names are a similar board's.
A reading its own list calls wrong or a guess is left out.

| Boards | Chip | Named voltages | Named temperatures | How sure | Source |
|---|---|---|---|---|---|
| ASUS TUF GAMING Z690-PLUS WIFI D4 | nct6798 | in1 ×5 +5V; in4 ×12 +12V; in10 ×1 Memory (DRAM) |  | a similar board is listed, not checked | LibreHardwareMonitor 9316 (TUF GAMING B760M-PLUS WIFI D4) |
| ASUS TUF GAMING B760M-PLUS WIFI D4 | nct6798 | in0 ×1.11 Processor core (Vcore); in1 ×5 +5V; in4 ×12 +12V; in10 ×1 Memory (DRAM) |  | listed, not checked | LibreHardwareMonitor 9316 |
| ASUS ROG MAXIMUS Z690 FORMULA, ROG MAXIMUS Z690 HERO, ROG MAXIMUS Z690 EXTREME GLACIAL, ROG MAXIMUS Z790 DARK HERO, ProArt B760-CREATOR D4 | nct6798 | in0 ×1 Processor core (Vcore); in1 ×5 +5V; in4 ×12 +12V; in12 ×1 Chipset (PCH) |  | listed, not checked | LibreHardwareMonitor 9531, 9574, 9619, 9694, 10405 |
| ASUS ROG STRIX B760-I GAMING WIFI | nct6798 | in0 ×1 Processor core (Vcore); in1 ×5 +5V; in4 ×12 +12V; in10 ×1 Memory controller | AUXTIN0 = Voltage regulator (VRM) | listed, not checked | LibreHardwareMonitor 9736 |
| ASUS TUF GAMING X570-PLUS (WI-FI) | nct6798 | in0 ×1 Processor core (Vcore); in4 ×12 +12V |  | listed, not checked | LibreHardwareMonitor 9236; lm-sensors Asus/TUF-GAMING-X570-PLUS.conf |
| ASUS ROG STRIX B550-F GAMING (WI-FI) | nct6798 | in0 ×2 Processor core (Vcore); in1 ×5 +5V; in4 ×12 +12V |  | listed, not checked | LibreHardwareMonitor 9972 |
| ASUS ROG STRIX B550-I GAMING, ROG STRIX X570-I GAMING | nct6798 | in0 ×2 Processor core (Vcore) |  | listed, not checked | LibreHardwareMonitor 9799, 9920 |
| ASUS PRIME Z370-A, Z170-A, ROG MAXIMUS X APEX, ROG MAXIMUS X HERO (WI-FI AC) | nct6793 | in0 ×2 Processor core (Vcore); in1 ×5 +5V; in4 ×12 +12V; in6 ×2 Processor graphics; in10 ×2 Memory (DRAM); in11 ×1 System agent (VCCSA); in12 ×1 Chipset (PCH); in14 ×1 Processor I/O (VCCIO) |  | listed, not checked | lm-sensors Asus/PRIME-Z370-A.conf; LibreHardwareMonitor 9131, 9167, 9497 |
| ASUS PRIME B650-PLUS | nct6799 | in0 ×1 Processor core (Vcore); in1 ×5 +5V; in4 ×12 +12V; in10 ×1 Processor memory interface (VDDIO) |  | listed, not checked | LibreHardwareMonitor 10039 |
| ASUS ProArt X670E-CREATOR WIFI | nct6799 | in1 ×5 +5V; in4 ×12 +12V |  | listed, not checked | LibreHardwareMonitor 10171 |
| ASUS TUF GAMING A620M-PLUS | nct6799 | in0 ×1 Processor core (Vcore); in1 ×5.02 +5V; in4 ×11.98 +12V |  | listed, not checked | LibreHardwareMonitor 9998 |
| ASUS ROG STRIX X670E-E GAMING WIFI | nct6799 | in1 ×5 +5V; in4 ×12 +12V | CPUTIN = Voltage regulator (VRM) | listed, not checked | LibreHardwareMonitor 10107 |
| ASUS ROG STRIX X670E-A GAMING WIFI, ROG STRIX X670E-F GAMING WIFI | nct6799 | in1 ×5 +5V; in4 ×12 +12V |  | listed, not checked | LibreHardwareMonitor 10107 |
| ASUS ROG CROSSHAIR X670E HERO, ROG CROSSHAIR X670E GENE | nct6799 | in0 ×1.11 Processor core (Vcore); in1 ×5 +5V; in4 ×12 +12V; in6 ×1.11 Processor SoC; in13 ×1.11 Processor memory interface (VDDIO) |  | listed, not checked | LibreHardwareMonitor 10071 |
| ASRock Z690 Extreme, Z690 Extreme WiFi 6E | nct6798 | in0 ×1 Processor core (Vcore); in1 ×3 +5V; in4 ×12 +12V; in5 ×2 Processor input auxiliary; in6 ×1 Memory (DRAM); in11 ×1 Chipset (0.82 V); in12 ×1 Chipset (1.05 V); in13 ×2 System agent (VCCSA) |  | listed, not checked | LibreHardwareMonitor 8622; lm-sensors ASRock/Z690_Extreme.conf |
| ASRock B550 Steel Legend | nct6798 | in1 ×3 +5V; in4 ×6.6 +12V; in5 ×1 Processor SoC; in6 ×1 Memory (DRAM); in14 ×2 Processor (1.8 V) |  | listed, not checked | lm-sensors ASRock/B550-Steel-Legend.conf |
| ASRock B650M-C, X870E Taichi | nct6799 | in0 ×1 Processor core (Vcore); in1 ×6.6 +12V; in4 ×3 +5V; in10 ×1 Processor SoC |  | listed, not checked | LibreHardwareMonitor 8872, 8930 |
| Micro-Star B450-A PRO (MS-7B86) | nct6797 | in0 ×1 Processor core (Vcore); in1 ×5 +5V; in4 ×12 +12V; in12 ×1 Processor SoC; in13 ×2 Memory (DRAM) | AUXTIN0 = Voltage regulator (VRM MOS); AUXTIN2 = Chipset (PCH) | listed, not checked | LibreHardwareMonitor 10674 |
| Micro-Star B360M PRO-VDH (MS-7B24) | nct6797 | in0 ×1 Processor core (Vcore); in1 ×5 +5V; in4 ×12 +12V; in10 ×1 System agent (VCCSA); in13 ×2 Memory (DRAM) |  | listed, not checked | LibreHardwareMonitor 10646 |
| Micro-Star MPG Z390 GAMING EDGE AC (MS-7B17) | nct6797 | in0 ×1 Processor core (Vcore); in1 ×5 +5V | CPUTIN = Voltage regulator (VRM MOS); AUXTIN0 = M.2 slot; AUXTIN1 = PCIe slot; AUXTIN2 = Processor socket | listed, not checked | LibreHardwareMonitor 10835 |
| Micro-Star Z270 PC MATE (MS-7A72) | nct6795 | in0 ×1 Processor core (Vcore); in1 ×5 +5V; in4 ×12 +12V; in10 ×1 System agent (VCCSA); in12 ×1 Chipset (PCH); in13 ×2 Memory (DRAM) |  | listed, not checked | LibreHardwareMonitor 10710 |
| Gigabyte Z690 AORUS ELITE, Z690 AORUS ELITE AX, Z690 GAMING X, Z790 AORUS ELITE, Z790 AORUS ELITE AX, B760 GAMING X, B760 GAMING X AX, B760M AORUS ELITE, B760M AORUS ELITE AX, B760M DS3H | it8689 | in0 ×1 Processor core (Vcore); in1 ×1.649 +3.3V; in2 ×6 +12V; in3 ×2.5 +5V; in5 ×1 Processor input auxiliary | Temperature 1 = System; Temperature 2 = Chipset (PCH); Temperature 3 = Processor, as the board reads it; Temperature 4 = PCIe x16 slot; Temperature 5 = Voltage regulator (VRM MOS); Temperature 6 = System 2 | listed, not checked | LibreHardwareMonitor 4302, 4493 |
| Gigabyte Z690 AORUS ELITE AX DDR4, Z690 GAMING X DDR4 V2, Z790 AORUS ELITE AX DDR4, B660 GAMING X DDR4, B760 GAMING X AX DDR4, B760M DS3H DDR4, B760M DS3H AX DDR4 | it8689 | in0 ×1 Processor core (Vcore); in1 ×1.649 +3.3V; in2 ×6 +12V; in3 ×2.5 +5V; in5 ×1 Processor input auxiliary; in6 ×1 Memory (DRAM) | Temperature 1 = System; Temperature 2 = Chipset (PCH); Temperature 3 = Processor, as the board reads it; Temperature 4 = PCIe x16 slot; Temperature 5 = Voltage regulator (VRM MOS); Temperature 6 = System 2 | listed, not checked | LibreHardwareMonitor 4137, 4385 |
| Gigabyte B650 EAGLE AX, B650 AORUS ELITE, B650 AORUS ELITE AX, B650 GAMING X AX | it8689 | in0 ×1 Processor core (Vcore); in1 ×1.649 +3.3V; in2 ×6 +12V; in3 ×2.5 +5V; in4 ×1 Processor SoC; in6 ×2.5 Memory supply (5 V) | Temperature 1 = System; Temperature 2 = Chipset (PCH); Temperature 3 = Processor, as the board reads it; Temperature 4 = PCIe x16 slot; Temperature 5 = Voltage regulator (VRM MOS); Temperature 6 = SoC regulator (VSoC MOS) | listed, not checked | LibreHardwareMonitor 2012 |
| Gigabyte X570 AORUS MASTER, X570 AORUS ULTRA, X570 AORUS PRO, X570 GAMING X, B550 AORUS MASTER, B550 AORUS PRO, B550 AORUS PRO AC, B550 AORUS PRO AX, B550 AORUS ELITE, B550 AORUS ELITE AX, B550 GAMING X | it8688 | in0 ×1 Processor core (Vcore); in1 ×1.649 +3.3V; in2 ×6 +12V; in3 ×2.5 +5V; in4 ×1 Processor SoC; in5 ×1 Processor VDDP; in6 ×1 Memory (DRAM); in7 ×2 +3.3V standby | Temperature 1 = System; Temperature 3 = Processor, as the board reads it; Temperature 4 = PCIe x16 slot; Temperature 5 = Voltage regulator (VRM MOS); Temperature 6 = Chipset (PCH) | listed, not checked | LibreHardwareMonitor 2161, 2191, 2220, 2536, 2569 |
| Gigabyte B550 VISION D | it8688 | in0 ×1 Processor core (Vcore); in2 ×6 +12V; in3 ×2.5 +5V; in4 ×1 Processor SoC; in5 ×1 Processor VDDP; in6 ×1 Memory (DRAM); in7 ×2 +3.3V standby | Temperature 1 = System; Temperature 3 = Processor, as the board reads it; Temperature 4 = PCIe x16 slot; Temperature 5 = Voltage regulator (VRM MOS); Temperature 6 = Chipset (PCH) | listed, not checked | LibreHardwareMonitor 2536; lm-sensors Gigabyte/GA-B550-VISION-D.conf |

## Written but untested

- **Beta 0.21.0's new parts**, simulated only so far (the tables above have the details):
  - Every motherboard chip on Windows, and every chip but the NCT6798D on Linux. Every board's voltage names.
  - A real kernel panic, hardware error or graphics driver reset, and a crash of a real PC of any kind (a blue screen
    was caused on purpose in a virtual machine: Cinder named it and showed the readings from before it).
  - Two batteries, a battery taken out; any Linux laptop. (On the MSI laptop the owner reports that the battery works.)
  - A real game compared over time, on either system.
  - A changed link speed, a sleep while latency is monitored, and every network notification. A
    cable was only pulled in the virtual machine: no loss was counted, and it went on by itself afterwards.
- **Pre-release 1 of Beta 0.21.0, Linux changes**, checked with made-up files; no run on a real PC is recorded
  here yet: the background service's status
  file readable only by its own account; a case fan whose speed can't be set handed back to the motherboard; custom
  fans at full speed when a temperature they went by goes missing; a boost limit below the sustained one refused by
  the service; no processor power worked out across a sleep; the energy counter picked by name; "hottest core" as
  the hottest core's (on AMD the hottest die's) own reading, empty on a PC that only has the whole processor's.
- **Pre-release 2's changes to fans and tuning**, checked with made-up files and stand-ins for the drivers only.
  TESTING.md says how to check each one on a real PC:
  - The Linux background service: a case fan at 100% handed back to the motherboard; full speed when the fan driver
    refuses to take a fan back; full speed for a fan the BIOS ran at a fixed speed, when it is given back; case fans
    taken over again after a sleep; headers that can only be measured (nct6775 and nct6776 chips); uninstalling and
    then setting up again, with and without a crash before it; a sleeping AMD card left asleep on a laptop with two
    graphics cards; the tune applied after sign-in where the home folder is encrypted; an NVIDIA card's fans handed
    back at a second try; the tune guard on a PC whose BIOS locks one or both power limits; applying a tune with a
    password on Ubuntu 22.04 and its relatives.
  - AMD tuning on Linux: Apply on RX 5000 and RX 6000 cards, on RX 400, RX 500 and Vega cards, and on a Ryzen laptop
    or a Steam Deck, whose built-in graphics Cinder leaves alone; clocks and voltage left at stock after a driver
    reset when the card had also refused a setting.
  - AMD tuning on Windows: the order in which a tune is applied, refused values, the hold on clocks and voltage after
    a crash (also after uninstalling and reinstalling Cinder), the minimum and maximum clock pair on an RX 6000 or RX
    7000, and the card put back to AMD's settings when Cinder is uninstalled.
  - After an AMD card was swapped for another: nothing of the old tune is applied until you choose (both systems).
  - PCs with two graphics cards: a Radeon with an NVIDIA card, two NVIDIA cards, two Radeons; which card a new tune,
    Stock settings and a preset are for; another card picked during a game session or a graphics test; the graphics
    test refusing to run with two cards it can't tell apart.
- **Pre-release 2's other changes**, checked by unit tests only:
  - Windows: the clocks of P-cores and E-cores, each from its own rated clock; processors with more than 64 threads;
    an AMD or Intel card's usage and video memory coming back by themselves after a driver update with Cinder open;
    network speed on a PC with Hyper-V or a VPN; staying awake through a long stress test or benchmark.
  - Linux: graphics use and video memory for each program on Intel's xe driver, and video memory with i915 on an Arc
    card; PCs with two processors; laptops with two batteries; eMMC and multipath NVMe drives; the benchmark on a
    system with a read-only root on Btrfs (openSUSE MicroOS or Aeon, Fedora Atomic, Bazzite); a sleep during a stress
    test; the single-core test on a Ryzen with preferred cores; Cinder refusing to close while a drive is being
    formatted; two games in one folder that are each a single AppImage file, listed as two games.
  - Both: a drive plugged in or pulled out showing on the Health page at once; games on a drive connected later;
    processors with 128 or more threads on Overview.
  - Names in Chinese, Japanese, Korean, Arabic, Hebrew and Thai, drawn with the system's fonts: tried with a small
    program on SteamOS and on the Windows VM, not in Cinder's window. Whether right-to-left text comes out in the
    right order wasn't checked.
- **Beta 0.20.0's new features on most hardware.** Run so far only as listed above (one Intel + AMD Linux PC,
  piece by piece, and a Windows VM without a graphics card). Never run on the real thing:
  - Thermal history: a real throttling event recorded from start to finish, on any PC. Throttle reasons from AMD
    processors with built-in graphics, Intel graphics, NVIDIA cards, and every Windows source (AMD's and Intel's
    drivers, NVIDIA's, firmware thermal zones). Naming the game that was running.
  - Tuning → Processor: core voltage and Intel's limit reasons (they need the changed background service), power
    limits locked by firmware, AMD processors. On Windows: which kind of
    core the two clock settings reach on a processor with P-cores and E-cores.
  - Stress tests: the
    graphics test on NVIDIA or Intel cards, on a PC with two graphics cards, on a real Windows graphics card; a real
    driver reset, crash or hang (only simulated ones).
  - Variable refresh: the card on screen on a real desktop; a monitor's rate seen varying; GNOME, wlroots, gamescope
    and X11 sessions; NVIDIA's and AMD's Windows drivers (written against their headers, checked against stand-ins
    only); Windows' own setting; the frame rate against the range.
- **Updates**: one that checks the release's signature, on a real Windows PC. (Without that check, 0.21.2 to 0.21.3 worked on
  the MSI laptop.)
- **Changing the game overlay's keybind on Windows** (Beta 0.20.0), with a real game in front.
- **Beta 0.20.0's health, drive and game features.** Run so far only as listed above (end to end on one Linux PC
  with three NVMe drives, without its window, and on a Windows VM with one virtual SATA disk and no graphics
  card). Never run on the real thing:
  - Windows on a real PC. The VM answered some of what wasn't known: Windows gives a SATA drive's SMART verdict
    and attributes, the benchmark's disk counters and the performance counters behind Drive activity without
    administrator rights, and deletes the benchmark's temporary file on a normal end, a Stop and a killed Cinder.
    One laptop's NVMe drive gave its health log and temperature. Still not known: a drive's temperature limits from
    Windows; whether a sleeping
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

These have code paths but have never been run on the real thing:

- **NVIDIA graphics cards** on Linux and Windows (NVML: temperature, power, clocks, fan, usage, VRAM, limit
  reasons). Only a stand-in library was used here. A tester with a GeForce RTX 4060 on Windows reported that the card's
  power is missing; Beta 0.22.0 asks the driver in two more ways, which haven't run on that card yet.
- **NVIDIA tuning (beta)** on Linux and Windows (beta.18, off by default): power limit, core and memory clock offsets
  and the and the fan curve, through NVML. One tester reports that tuning works on a PC with an NVIDIA card; the model, the system and the settings tried aren't recorded. Its limits, and the calls that set power, clocks and
  fans, are checked by unit tests against a stand-in for the driver.
- **AMD graphics cards' own sensors on Windows** (ADL sensor log: temperatures, clocks, fan, power, voltage and
  memory-controller load; usage and VRAM stay with Windows' counters). Up to beta.12 Cinder never read them, most
  likely because its check for AMD's ID didn't match the form the library uses (1002, not hex 0x1002); a tester's
  RX 7800 XT report showed only that the library wasn't used. beta.13's fix hasn't run on a real card.
- **AMD graphics tuning on Windows** (since beta.8, now in beta, off by default): one tester's RX 7800 XT took power limit,
  max and min core clock and max voltage through AMD's ADLX library (see above). Not yet confirmed: memory clock, fan
  curve and Zero RPM; re-applying at sign-in; the crash check that leaves out the risky settings; whether it works
  without administrator rights; whether AMD's driver reports heat as the limit on an RX 7900 XTX that is merely warm,
  as its flag on Linux does. The order of an apply, refused values and the hold after a crash ran on the VM against a
  stand-in for AMD's driver. The function tables were checked against AMD's ADLX 2.0 headers
  (`tools/check_adlx_vtables.py`), and on the VM, which has no AMD driver, Cinder said so and changed nothing. RX 500
  and Vega cards stay monitoring-only.
- **The Windows game overlay and its FPS over a real game**: run on one laptop with Intel graphics (Beta
  0.21.0-pre.2) over two Direct3D games, one from Steam and one from the rebuilt Epic Games launcher that runs with
  anti-cheat. The overlay showed over both, with FPS and frame times, and each game's session recorded its frame
  rates. Only after the FPS permission was given and Windows signed in again: before that the line shows a dash.
  Nothing checked the numbers against another counter. A Direct3D 11 game in exclusive fullscreen, and Counter-Strike 2 in
  fullscreen, hid the overlay on that laptop later; borderless and Direct3D 9 fullscreen showed it,
  and Vulkan and OpenGL games use a different Windows record (the graphics kernel's) that nothing has exercised.
- **Intel graphics** on real Linux (i915 and xe) and Windows. Beta 0.19.0 corrected which files Linux reads, from the
  drivers' source, and added Intel's driver library (IGCL) on Windows; all of it ran only against simulated cards
  (made-up sensor files, and a stand-in for the library's functions).
- **Beta 0.19.0's AMD processor boost switch, favored-core clocks, and case fans following an NVIDIA or Intel card**: checked
  by unit tests with made-up sensor files only.
- **beta.10's NVIDIA green and Intel teal** were only checked with a color-blindness palette checker beside the
  processor's blue, not seen with a real card of either kind.
- **Real graphics cards on Windows other than one RX 7800 XT.** That card drew Cinder's window normally (Vulkan,
  not safe mode) with Cinder loading system libraries only from System32; if a driver doesn't load that way,
  Cinder falls back to safe mode.
- **Real AMD Ryzen processors on Linux** (k10temp, zenpower, amd-pstate tuning), and laptops with two graphics cards.
- **Computers with two or more real graphics cards** (the picker in Settings → Troubleshooting). The AMD card Cinder
  tunes can be another one than the card picked there; the Graphics tab names the card its settings are for.
- **Windows 10.** Only Windows 11 was run.
- **Hybrid Intel CPUs on Windows**: P-cores and E-cores are told apart from what Windows says about each core, and
  each core's clock uses its own rated clock. Not yet seen on a real one.
- **Real desktop sessions other than SteamOS's**: GNOME, KDE on other distributions, X11. Containers only drew
  into a virtual X server.
- **Cinder's own title bar on Linux** (beta.14) under compositors other than KWin on the SteamOS PC (where its
  owner uses it daily): GNOME and other Wayland desktops, KDE on other distributions, and X11.
- **The Display page on real monitors** (beta.14) other than the SteamOS PC's one TV over HDMI. Untested: GNOME
  and other Wayland compositors (only the current mode), X11 (no compositor details), several monitors at once,
  two graphics cards, TVs over HDMI 2.1, laptops' built-in screens, and the HDR, bits per color and color format
  read-outs on Windows (the Windows VM has no real monitor or graphics card).
- **Formatting a drive** (beta.14, on the Drives page since beta.15) on Linux other than the SteamOS PC (where
  its owner formatted an NVMe drive with beta.15), on USB sticks, SD cards and spinning drives, and on any real
  Windows PC: on Windows the flow ran only on the VM (beta.14 from the System page, beta.15 from the Drives page)
  up to Windows' Format window, without pressing Start.
- **The Drives page on a real Windows PC** (beta.15): it ran only on the VM, whose drives are a virtual system disk
  and a VHDX file. The kind and temperature of one laptop's NVMe drive were right (`--self-test`, without the page);
  real SATA and USB drives are untested.
- **Drive temperatures on Windows** (beta.14) from more than one NVMe drive, **SATA drive temperatures on Linux** (`drivetemp`), and spinning
  drives showing none on either system (simulated only; the PC above has only NVMe drives).
- **Network details on Windows** (beta.14): link speed, router and adapter name have no real-PC report yet.
- **The background service's boot-option methods** on a real machine: update-grub (Debian, Ubuntu), rpm-ostree (Fedora
  Atomic, Bazzite), grubby (Fedora, RHEL) and kernelstub (Pop!_OS).
- **Display scaling above 150%**, and 150% chosen in Windows Settings (the VM only offers it through the registry).
- **Real thermal throttling** (beta.9's red temperatures): only shown with simulated readings. Linux reads Intel's
  throttle counters. A Ryzen's assumed 95 °C limit only ever says "At its temperature limit", and an NVMe drive's own
  warning temperature only ever says "At its warning temperature"; neither is called throttling. The GPU uses the
  driver's limit reasons.
- **Wi-Fi** on the Network page (signal strength and, since beta.14, the current rate, Linux); the PC above has
  Wi-Fi switched off.
- **Appearance set to System on a light desktop, and on other desktops** (GNOME, KDE elsewhere): Linux asks the
  desktop portal; so far only this PC's dark KDE desktop has answered.
- **Updating with a full set of real settings on Windows**: beta.6 to beta.7 was tried with saved window state
  only. On Linux, beta.4 to beta.6 over HW Stats with real settings, on the PC above.

## Known limits

- Thermal history only knows what the hardware reports. Not reported: AMD desktop processors on Linux, every processor
  on Windows without the hardware service, and AMD processors with it (where the firmware has thermal zones, a zone
  that is limiting is recorded, named as the zone's; with the service an Intel processor's own reasons are read once a
  second, which has run on one laptop only), graphics cards on nouveau or radeon, AMD cards older than RX 5000 on
  Linux. RX 5000 and RX 6000 cards should report it, but none has been tried. On an RX 7900 XTX the card's "hotspot"
  flag is known to stay set when cool, so on Linux Cinder ignores a temperature flag while that temperature reads more
  than 3 °C under the card's own limit; closer than that, a flag that is always set can still be taken for throttling.
  Windows doesn't tell a card's limits, so there a flag is ignored below fixed temperatures: 100 °C hotspot, 90 °C edge
  and 98 °C memory. Games are named from the library where the game is in it; failing that from Steam on Linux ("Steam
  game" and its number) and from the full-screen program on Windows (a full-screen browser counts). On Windows the
  library only names a game while Game sessions is switched on. An event that runs past midnight counts on the day it
  started. "Performance lost" is an estimate from the clock, not frames. Intel's counters don't say how many throttle
  bursts ended, so a long one that begins in the same second an earlier one ended shows only once its own end is
  counted. Events don't span a sleep.
- Processor tuning on Windows: only the active power plan, and only its main values, so Game Mode or another
  Windows power profile can override them; after switching plans, click **Apply again** under **Limits side by side**.
  The tab shows the plugged-in values.
  Processors with more than two kinds of core get no clock control.
- Processor core voltage and limit reasons on Linux: Intel Core from Sandy Bridge on, with the background service; the
  service reads each core's voltage once a second, which briefly wakes idle cores. On a PC with two or more
  processors, the overall processor temperature (also for the temperature alert), processor power (and with it the
  processor's part of total power), power limits, core voltage and limit reasons are the first processor's only. Core
  count and clocks cover all of them, and so do core temperatures on Intel.
- Stress tests: the processor test is a steady full load, not a torture test (no AVX2 or AVX-512, almost no memory),
  and on Windows it can be stopped for heat only where the hardware service reads the processor's temperature, and
  its single-core mode isn't tied to one core. The graphics test
  doesn't detect wrong pixels or test video memory; a driver reset is only confirmed on Linux 6.14 or newer and
  through Windows' event log; on Linux with two graphics cards the desktop decides which one draws: Cinder ends the
  test, without a saved result, when another maker's card or an NVIDIA card of another name answered, and between two
  AMD or two Intel cards it relies on the driver doing as asked. With two cards Cinder can't tell apart, the test
  doesn't start: on Windows two of the same model number, which close relatives share (a Radeon RX 9070 and a 9070
  XT), and on Linux two NVIDIA cards their driver gives the same name (which it also does for some versions of a card,
  such as an RTX 4060 Ti with 8 GB and one with 16 GB). Its safety limits are the same defaults for every card. Scores
  only compare runs of the same test and level on the same PC. On Windows Cinder keeps the PC from going to sleep by
  itself during a stress test or a drive benchmark (Windows may ignore that on battery, and closing the lid still
  sleeps); on Linux nothing does. A sleep ends the test on both.
- Variable refresh: "in use now" on Linux is what the desktop asked the driver for (and only when the driver
  reports the output as capable and the mode is inside the range), not a measurement of the panel.
  The setting can only be read on KDE Plasma. AMD's Windows driver has no "active" state and Intel's reports
  nothing, so those say "Can't be verified". On Linux the frame rate is known only during a game session, once that is set up. Low framerate compensation at work is an
  inference and is labeled as one.
- Health: only what a drive reports about itself. USB enclosures and RAID controllers often pass nothing on, and the
  page then says "Not available" with the reason. On Linux a reading is as fresh as UDisks2's own (about every 10
  minutes), NVMe needs UDisks2 2.10 or newer, and without UDisks2 only the temperature and its limits are shown. A
  SATA drive's wear isn't turned into a percentage: its maker-specific attributes are shown as the drive gives them,
  and its power-on time is taken to be in hours, as most drives count it. Estimated life left needs 3% of the rated
  lifetime used and 14 days of Cinder's own readings, and is the rated endurance, not a failure date. If the PC's
  clock was wrong for a few days and is then set right, up to three days of saved readings can be dropped; more days
  ahead than that stay in the file, but aren't shown until their date comes. On Windows: a drive that won't say
  whether it spins (some USB enclosures) is treated as a hard drive, so it is read only at start, when it is plugged
  in and on Refresh, and shows no live temperature (Health gives the drive's own temperature attribute, where it has
  one, as it was when its health was read) and no byte totals; a hard drive spun down by its own timer may still
  report itself awake, so starting Cinder or pressing Refresh could wake it once; memory errors that couldn't be
  corrected aren't counted; at most the newest 1,000 events are read (new errors are told apart by their record
  numbers, so they keep being counted when the log is full, but more than 1,000 new ones between two readings count as
  1,000), and errors already in the log when Cinder first looks are counted without a notification. Also on Windows:
  the limits a SATA drive sets for its attributes ("Fails at") are left out, because Windows shows them only to
  administrators; a SATA drive's cards take only its power cycles and bad sectors from its attributes, so power-on
  time can read "Not reported" on the card while the table below has it; and where Windows has no temperature for a
  drive that isn't NVMe, the one shown is the drive's own attribute 194 (else 190), as old as the health read and
  marked "when read". That attribute is read the way most drives fill it; a drive that fills it differently could show
  a wrong but believable temperature. The Drives page and Overview show no temperature for such a drive: they only
  show live ones.
- Memory errors need error-correcting memory. Without it nothing counts them, and Cinder says so instead of
  showing zero. It never infers a memory error from crashes or anything else.
- Drive benchmark: it measures through the filesystem, so encryption, the filesystem and a USB enclosure are part of
  every figure. A filesystem that doesn't allow reads and writes past the cache is refused. One that spans several
  drives can't be checked against one drive's counters: it only runs with "Run without the cache check" on, and its
  figures are marked "Not verified". So are those of a drive Linux was told not to count for (`queue/iostats` is 0).
  The queue depth of the tests in order is fixed at 8. On Windows, Cinder can't tell whether BitLocker is on, so it
  isn't noted there (a folder encrypted with Windows' own file encryption is), and Windows only shows that you may not
  create files when the run starts. On Linux, ZFS pools and files mounted as drives aren't offered; on FAT, exFAT and
  NTFS the file keeps its name for the run, inside a "Cinder benchmark" folder, so a killed Cinder leaves it until the
  next start, and a file left behind is only found again when the drive is mounted in the same place. On FAT32 drives
  only the 256 MiB and 1 GiB files are offered, because FAT32 can't hold a file of 4 GiB or more. On Windows, write
  figures from before pre-release 2 don't compare with later ones: Cinder wrote past the drive's own cache then. The
  file size you chose goes back to 1 GiB when Cinder restarts (seen on the VM).
- Drive activity: recorded only while Cinder is open; the rest are gaps. Old activity is deleted a whole month at a
  time, when Cinder starts with recording on, once all of that month is past the limit: up to a month more than you
  chose can still be there, and nothing is deleted while recording is off. A month also waits until enough newer
  months are saved (2 for 30 days, 4 for 90 days, 13 for a year), so months without a recording keep older ones
  longer: that way a PC whose date jumps far ahead doesn't lose its history. The slow-period lines are Cinder's own
  rule of thumb; the list shows the newest 200 of a range, and the graphs shade all of them. A time typed for a Custom
  range inside the hour that repeats when the clocks go back is read as one of the two. A minute's busiest programs
  are kept only when all programs together moved 64 MB or more in it, and what a program did between Cinder's last
  look (every 5 seconds) and its exit isn't seen. Where Linux was told not to count for a drive (`queue/iostats` is
  0), the live graphs say "Not reported" but a saved range shows that drive as idle. On Windows a spinning hard drive
  has no byte totals (Cinder doesn't open it, to leave it asleep), one swapped for another under the same number isn't
  noticed until Cinder restarts, and drive numbers above 31 aren't looked at. If Cinder is ended without its window
  closing (killed, or a logout), up to five minutes of drive activity and a minute of a game session are lost (seen on
  the VM: about four minutes, and 29 seconds). The last hour comes from memory, so after a restart its graphs and
  totals hold only what this start of Cinder has read, even where an earlier start saved more for the same hour: the
  page then heads it "Since Cinder started…" and points to 24 hours, which has all of it. In the second in which the
  hardware is found again (a drive plugged in or pulled out, or the hardware searched again from Settings) the bytes
  stay exact; on Linux the operations, response time and busy time are carried across for every drive that is still
  the same drive, and on Windows those figures are of the short time since the new start of counting, or not reported.
  "Operations waiting" is the system's own average queue length, "Not reported" where the system doesn't count it.
  About one saved minute in 34 counted 59 seconds watched instead of 60 on the VM; its bytes were exact. In a narrow
  window the list of slow response periods can cut a long drive name short, so two drives of one model can read alike
  there.
- Drive activity per program is never by drive: neither system says which drive a program used. Linux gives the
  figures for your own programs only; Windows counts all of a program's reading and writing, network included.
- Game library: only the launchers listed above are read. Steam's non-Steam shortcuts aren't read and Steam's own play
  time isn't taken over: time played is what Cinder recorded. Covers exist only for Steam games, Xbox games with a
  PNG logo and Epic Games games. An Epic Games cover that isn't on the PC comes at the next start of Cinder with the
  PC online, at most 60 per start, and not at all with its switch off; one the server refuses is asked for again at
  every start. With the old Epic Games launcher, covers depend on a catalog file whose format hasn't been checked
  against a real one. Two launchers' entries are joined only when they are the same folder: the same game installed twice, by
  two launchers in two folders, stays two entries, each labeled with its launcher and drive, with its own sessions
  (joining by name would also join different games that share one). Removing a game you added doesn't ask first; its
  sessions stay in the list. A launcher installed while Cinder runs is found by itself within about a minute where its
  files are in the usual place (seen on the VM with a made-up Epic Games record and Steam library together; Steam
  alone wasn't tried). A Steam, Epic Games, GOG, Heroic or Legendary game on a drive that is connected later shows by
  itself within about a minute (tried with made-up installs only). On Windows, Xbox app games on a drive letter that
  wasn't there at the last scan, and a Steam client installed later somewhere unusual, are found at the next Rescan or
  restart; an Epic game installed to a network path (`\\server\share`) isn't listed, so add it by hand (one on a
  mapped drive letter is listed). Where several Steam games share one folder, Windows gives the session to the one
  Steam says is running, or to the first by name when Steam names none of them, and on Linux such a game started outside Steam gets no session. Once a minute Cinder looks at the dates of
  a few launcher files on every fixed drive, and at the folders of recorded games that aren't there now; whether that
  can wake a sleeping hard drive hasn't been checked.
- Game sessions: only while Cinder runs, and only for games in the library that aren't hidden. A sleep, or 30 seconds
  without a look, ends a session; a game still running afterwards starts a new one. A game is known by where its
  program is installed, so a game in a system folder has to be added by its path, and a program whose path Windows
  won't give to Cinder (a protected or elevated one) or that runs under another account isn't seen. The tune's name is
  the one at the session's start (a change is only flagged; each session also keeps a fingerprint of the tune's
  settings, so a comparison can tell two tunes of one name apart, which sessions from pre-release 1 and older don't
  have), the screens' modes are those of every screen at the start, not the game's own resolution, and the drive's
  figures are everything read and written on it by any program, counted from when the session opens (about 20 seconds
  in). A session's times run from the first look that saw the game to the last, and Cinder looks every 5 seconds, so a
  session can come out a few seconds shorter than the game ran (42 seconds for a 45-second stand-in on the Linux PC).
  A game that ended less than about 5 seconds before Cinder was closed can still be marked cut short. A session
  belongs to the graphics card it started with: while another one is picked in Settings, it has no graphics readings.
  Lengths are cut to the minute, not rounded: a 90-second session reads "1 min". Frame rates: Windows only; counted
  from when the session opens; waits of over a second between frames aren't frames; lows and percentiles are within
  1.5%; with several programs of one game drawing, the busiest counts. If Cinder is killed on Windows, the frame
  counter's trace ("Cinder FPS 1" on the VM) keeps running until Cinder is next started in the same Windows sign-in,
  or the PC restarts; a normal close and signing out of Windows stop it. While a set-aside `game-sessions.bad.json`
  lies in the settings folder, graph files that no longer belong to a session aren't cleared. (An earlier set-aside
  copy is kept beside it with a number in its name; that one doesn't hold them back.)
- polkit older than 0.106 (Ubuntu 22.04 and its relatives) has no rules folder, so applying a tune asks for the
  password each time instead of once at Setup.
- On Arch and other systems without `update-grub`, rpm-ostree, grubby or kernelstub, the GPU tuning boot option
  has to be added by hand; the Tuning page shows the exact text.
- Case fans can't follow Intel's integrated graphics (it has no temperature of its own on Linux); set them to follow
  the CPU.
- Intel graphics on Linux: no VRAM figure for the card (the drivers only share it through `/dev/dri`, which Cinder's
  sensor reading never opens); the Processes page shows VRAM for each program where the driver reports it. Usage shows
  a dash where the kernel's driver doesn't count each program's graphics time: kernels before 5.19, graphics older
  than Broadwell, some newer laptop chips and Arc cards before about kernel 6.5, and the xe driver before 6.11 (from
  the kernel's source, not from tests).
- AMD tuning on Linux: RX 400, RX 500, Vega 56 and Vega 64 cards have no clock controls, and RX 6000 and older no fan
  controls; Zero RPM needs Linux 6.13 or newer. Graphics built into a processor (Ryzen laptops, Steam Deck) aren't
  tuned.
- An AMD tune remembers which kind of card it was made for, by the card's model on Linux and by AMD's name for it on
  Windows. Two cards of the same model can't be told apart, and a Windows driver that renames the card makes Cinder
  ask once. A tune last applied with pre-release 1 or older names no card, so it still goes onto a swapped card until
  the next Apply.
- The first Set up… after updating from pre-release 1 or older sets the graphics card and the processor to your tune,
  or to stock where the tune has nothing for them, once, even if another tuning program had set them.
- Laptops with a second graphics card: on Linux Cinder never wakes a sleeping card, but reading an idle one once a
  second can keep it from going to sleep, which costs battery. On Windows Cinder reads the card on every update, also
  when minimized, so it may never power down, and Cinder never shows it as asleep. Closing Cinder lets it sleep. Not
  tried on a real laptop of either kind.
- AMD processors on Linux: no power limits (the kernel offers none); set PPT in the BIOS.
- Case fans are only controlled on Nuvoton (nct67xx) motherboard chips. The fans of the other chips in the table above
  are read, charted and can be renamed, where Linux has a driver for them; a second chip's are on the Sensors page only.
- Case fans: a fan that never reports a speed (no speed wire, or run from a hub) can't be listed or set up, because
  its header looks the same as an empty one. On Linux, a header the BIOS itself runs at a fixed speed looks the same as one
  Cinder runs: if you give it a rule, then when you take the rule off or Cinder's service stops, that fan runs at full
  speed until the PC restarts. On Windows such a header is left alone.
- On Windows, Command Prompt doesn't wait for Cinder's command-line options; use
  `start /b /wait cinder --self-test`.
- Motherboard sensors: no board's voltage names or multipliers were checked against a meter. On Linux before 6.5, inputs
  9 to 11 of an NCT6798D or NCT6799D may come at half their value, so they stay unidentified there. Fan names go by the
  header's number, so they carry over to a new motherboard. An overlay line keeps the name and the multiplier it was
  added with: add it again to get a new name or a corrected voltage. The processor's voltage on the other pages is the
  requested one, not a measured one.
- Crashes and errors: only what the system logged and still keeps. A category is a guess with its reason beside it, not
  a cause. At most 500 events are kept, the oldest Low ones going first. The list is read every 10 minutes. A crash can
  take the sensor log's last minute or two with it, and there is nothing for the time Cinder was closed; where nothing
  says when the PC went down, the page shows the last saved minutes and says so. Corrected memory errors can show both
  here and in Drives and memory's own count.
- Battery: charges, use and time on battery while Cinder was closed can be missing. If Cinder is killed or ended with
  the session, up to an hour of them is lost. A battery without a serial number that is swapped for one of the same
  model shares its history. At most 8 batteries are remembered.
- Performance over time: a game's own settings and updates can't be read. "Processor clock" is the clock the system
  reports, not one weighted by work. A graphics clock is only judged at 90% use or more, because a frame limit alone
  moves it. A slow decline over many weeks can stay under the threshold at every step, and a change becomes the new
  normal after some more sessions and is then no longer shown.
- How sure that comparison is, from made-up sessions only. With 3,000 histories of 30 sessions in which nothing
  changed, looked at after every session, 0.051% of the looks were wrong on Windows (1.10% of the histories had one,
  all of them 1% or 0.1% lows with low confidence) and none on Linux. With three times the scatter it was 2.15% of the
  looks and 38% of the histories on Windows, 0.75% and 15% on Linux. A 12% drop in frame rate was found in 86.5% of
  cases after 3 worse sessions and 92.0% after 8 when a game's sessions differ by 1%, but only in 59.9% and 78.9% when
  they differ by 3%: such a drop is often missed. A 20% drop was always found. A lower threshold finds smaller changes
  and gives more false alarms.
- An older version of Cinder that rewrites `game-sessions.json` drops the readings under load that this one added.
- Network: the router is found over IPv4 only. Loss counts only targets that have answered before. Up to 5 minutes of
  latency figures are lost when Cinder closes. A Wi-Fi's band on Windows comes from its channel, so 6 GHz can't
  always be told from 2.4 and 5 GHz. Latency is only measured while Cinder is open and monitoring is on. Traffic inside
  the PC is never counted.
- Updates: since Beta 0.21.3 the release's checksum list has to be signed with Cinder's own key. Beta 0.21.2 and older
  don't check that, and neither does a first download from the releases page. The Windows files aren't code-signed.
- Updates: if a new version is put in place but crashes as it starts, Cinder can't go back by itself; install the
  older one from its release page.
- Updates: a portable copy gets the new programs only, not the new README and license files. A download is dropped if
  Cinder closes before **Restart and update**.
- Updates need curl, and `tar` on Linux. There are no files for ARM computers, so those are only told that a version
  is out.
- The speed test needs curl. Windows 10 (1803 and later), Windows 11 and SteamOS include it; a few minimal Linux
  installs don't. After several tests in a row Cloudflare turns tests away for a while; Cinder says so rather than showing a wrong figure.
- CPU temperature and power on Windows only with the PawnIO driver and Cinder's hardware service; without them
  there is none, and so no red throttling temperature (Windows gives Cinder none without a kernel driver). With them:
  only the first processor of a PC with two; AMD's temperature limit is an assumption; no power reading for the
  first second and none across a sleep; the readings stay away if the service stops while Cinder is open, until
  Cinder is closed and opened again. The motherboard's sensor chip: 13 chips, the first chip only, none read on a real
  board; a service from one of its pre-releases reads no voltages until **Update…** is clicked; a chip that is
  not found when the service starts is not looked for again until Cinder is closed and opened again. The service's
  status file can be read by every user of the PC.
  [docs/windows-driver/limits.md](docs/windows-driver/limits.md) has the full list and the open security concerns.
- Spinning hard drives never show a live temperature, on purpose: asking for it can restart their spin-down timer.
  On Linux, SATA SSDs show one only with the `drivetemp` module loaded. The Health page shows the temperature
  from such a drive's last health read instead, where it has one, marked "when read".
- In a window too short for the whole page list (a maximized window on a 1280×800 screen), the list scrolls a
  little while the sidebar shows a running stress test, benchmark or recording, so its last entry is partly cut
  until you scroll. A shorter window still drops those status lines.
- On the Linux test PC (an ASUS board with a Nuvoton fan chip), a reading pass that asks the fan chip waits 60 to 90 ms
  for it; the others take 1.4 ms. With the window on screen that is about every other pass on the Tuning, Sensors and
  Game overlay pages and one in 5 on the others, so a case fan's speed there can be up to four passes old. With the
  window hidden it is one in 60 (one in 10 during a recording, a stress test or a drive benchmark). Other boards haven't
  been measured.
- A damaged font on the PC can close Cinder when a name needs that font (Cinder uses the system's fonts for scripts its
  own don't have, such as Chinese). The fault is in a drawing library Cinder uses. Safe mode doesn't load the system's
  fonts, so it avoids this.
- On Windows the title bar is drawn from Windows' own, sometimes stale, idea of the theme. Cinder sets it again for
  a few seconds after a theme change, but a later settings change (a new wallpaper, say) can leave it in the other
  color until the next theme change. The window's content is unaffected.
- On Linux Cinder draws its own title bar (beta.14; before, KDE drew it in Breeze colors), so the window has no
  shadow and right-clicking the top shows no window menu; on KDE, Alt+F3 opens that menu. On a real desktop it has
  only run under KWin on the SteamOS PC.
- Display page: on Linux, no bits per color or color format (KDE's protocol doesn't send them, and reading them
  from the driver would mean opening `/dev/dri` for more than the variable refresh read). On Windows, no scale, and a monitor
  turned off in Windows' display settings isn't listed. With two graphics cards that both use a port name such as
  HDMI-A-1, the compositor's details go to the first. Modes listed only in a DisplayID extension aren't read.
- Formatting: whole drives only, as exFAT or ext4 on Linux (exFAT needs its mkfs tool installed; with no UDisks2
  there's no Format… button). On Windows a drive with no drive letter or several gets no button; use Disk
  Management. On Linux a GRUB boot partition that is neither mounted nor in /etc/fstab isn't recognized as one.
- With Appearance set to System, Cinder on Linux asks the desktop's settings portal for light or dark. Where no
  portal runs (some minimal window managers), it can't tell and stays dark; choose Light in Settings → Appearance
  there. Seen in a KWin session without a portal.

## Not supported

- 32-bit and ARM computers, macOS.
- Tuning Intel graphics cards, on Linux and Windows. On Linux also tuning graphics built into an AMD processor.
- On Windows: setting processor power limits (boost and maximum clock are set through the power plan; with the
  hardware service the limits are shown), and controlling case fans on ITE chips or while Cinder is closed. Core voltage, power
  limits and limit reasons of AMD processors.
- On Windows: the game overlay over games in exclusive fullscreen (Cinder draws it from outside the game), and FPS
  for web browsers (they draw from a helper program).
- CPU temperature and power on Windows without the PawnIO driver and Cinder's hardware service (see "Beta 0.21.0
  pre-release 1's hardware readings on Windows" above).
- Game launchers other than Steam, Epic Games, GOG Galaxy, the Xbox app, Roblox, the Battlestate Games launcher and the
  Minecraft launcher on Windows, and Steam, Heroic, Legendary, Sober and the Minecraft launcher on Linux (without Heroic's Amazon games). Heroic and Legendary on Windows, the EA app, Ubisoft Connect, Battle.net,
  Rockstar Games, Riot, Amazon Games, itch, Lutris and Bottles keep their records in forms Cinder can't open or that
  couldn't be checked; add their games by hand.
- Frame rates on Linux for games outside Steam's own package, so none in the comparison of such a game's
  performance over time either.
- Traffic of each program over UDP, and of other accounts' and the system's programs, on Linux.
- Opening crash dump files (they need an administrator), and finding out the cause of a crash.
- Setting a battery's charge limit or calibrating it.
- Sessions of a game installed as a Flatpak app of its own (games a Flatpak Steam starts are
  recognized by Steam's launch line instead, not tried for real): its program's path only exists inside its sandbox,
  so it can be neither picked from the running programs nor added by path.
- Drive activity per program and per drive together, on either system; on Linux, other users' and the system's
  programs.
- Benchmarking a bare drive (it would destroy what is on it), or a network, FUSE, in-memory or read-only
  filesystem.
- Memory error counts without error-correcting memory, and uncorrected memory errors on Windows.
- Starting a drive's self-test or changing a drive's settings: the Health page only reads.

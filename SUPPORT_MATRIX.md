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
| Debian 12, Ubuntu 24.04, Fedora 45, Arch, openSUSE Tumbleweed, AlmaLinux 9.9 (containers, Xvfb, Mesa llvmpipe) | `--self-test`, install from the tarball, window open for 15 s in normal and safe mode, uninstall | Pass. |
| Debian 11 (container) | `install.sh` | Refuses with "Cinder needs a newer Linux: glibc 2.34 or later", as intended. |
| Background-service Setup script, with system commands stubbed (containers) | Ubuntu 22.04 with polkit 0.105, no systemd, Debian with `update-grub` working and failing, no AMD card | Pass: installs, refuses cleanly without systemd, never aborts on a boot-loader failure, and uninstalls everything. No real boot loader was changed. |
| Simulated sensor files (fake `/sys`) | Ryzen desktop (k10temp), Ryzen laptop with integrated graphics and battery, Ryzen AI 300, Intel graphics (i915 and xe), NVIDIA with a stand-in NVML library, a virtual machine, a laptop with two graphics cards | Pass: names, temperatures, power and the integrated/discrete split come out right. Real drivers may still differ. |

## Where beta.14's new readings come from

| | Linux | Windows |
|---|---|---|
| Display page and System → Displays | The kernel's DRM files: which ports have a monitor, and each one's EDID. On KDE Plasma (Wayland), KWin's output devices add the current mode, scale, HDR on or off and variable refresh; other Wayland desktops give the current mode only. Cinder never opens `/dev/dri`. No bits per colour or colour format. | Windows' active display paths (QueryDisplayConfig): current mode, port, HDR on or off, bits per colour and colour format; the EDID from that monitor's own registry key. No scale or variable refresh state. |
| Drive temperature | The drive's hwmon sensor: NVMe always, SATA only with the `drivetemp` module loaded. Nothing for spinning drives (`queue/rotational`). Read every 10 s. | Windows' storage temperature query (StorageDeviceTemperatureProperty), opened for queries only. Nothing for spinning drives (seek penalty). Read every 10 s. |
| Network adapter details | Link speed from the kernel (wired) or the current Wi-Fi rate (wireless extensions); the adapter's name from udev's hardware database. | Wi-Fi or wired, link speed, router and the adapter's name from GetAdaptersAddresses. |
| Formatting a drive | UDisks2 over D-Bus (busctl), with polkit asking for a password when the system wants one: erase the whole drive, then one exFAT or ext4 partition. Cinder never runs as root here. | Windows' own Format window (SHFormatDrive) for the drive's one letter, after checking it's still the same drive. |

Monitor serial numbers, and KWin's model name when it is the serial, are never kept, shown, copied or reported.

## Written but untested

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
  Intel's throttle counters, the CPU's own limit (Intel) or 95 °C (Ryzen), and each NVMe drive's warning
  temperature; the GPU uses the driver's limit reasons.
- **Wi-Fi** on the Network page (signal strength and, since beta.14, the current rate, Linux); the PC above has
  Wi-Fi switched off.
- **Appearance set to System on a light desktop, and on other desktops** (GNOME, KDE elsewhere): Linux asks the
  desktop portal; so far only this PC's dark KDE desktop has answered.
- **Updating with a full set of real settings on Windows**: beta.6 to beta.7 was tried with saved window state
  only. On Linux, beta.4 to beta.6 over HW Stats with real settings, on the PC above.

## Known limits

- polkit older than 0.106 (Ubuntu 22.04 and its relatives) has no rules folder, so applying a tune asks for the
  password each time instead of once at Setup.
- On Arch and other systems without `update-grub`, rpm-ostree, grubby or kernelstub, the GPU tuning boot option
  has to be added by hand; the Tuning page shows the exact text.
- Case fans can't follow Intel's integrated graphics (it has no temperature of its own on Linux); set them to follow
  the CPU.
- Intel graphics on Linux: no VRAM figures (the drivers only share them through `/dev/dri`, which Cinder never opens).
- AMD processors on Linux: no power limits (the kernel offers none); set PPT in the BIOS.
- Case fans are only read and controlled on Nuvoton (nct67xx) motherboard chips, not ITE or nct6687.
- On Windows, Command Prompt doesn't wait for Cinder's command-line options; use `start /wait cinder --self-test`.
- Network page on Windows: no Wi-Fi signal strength yet.
- The speed test needs curl. Windows 10 (1803 and later), Windows 11 and SteamOS include it; a few minimal Linux
  installs don't. After several tests in a row Cloudflare turns tests away for a while; Cinder says so rather than showing a wrong figure.
- No CPU temperature on Windows, so no red throttling temperature for it (Windows gives Cinder none without a
  kernel driver).
- Spinning hard drives never show a temperature, on purpose: asking for it can restart their spin-down timer. On
  Linux, SATA SSDs show one only with the `drivetemp` module loaded.
- On Windows the title bar is drawn from Windows' own, sometimes stale, idea of the theme. Cinder sets it again for
  a few seconds after a theme change, but a later settings change (a new wallpaper, say) can leave it in the other
  colour until the next theme change. The window's content is unaffected.
- On Linux Cinder draws its own title bar (beta.14; before, KDE drew it in Breeze colours), so the window has no
  shadow and right-clicking the top shows no window menu; on KDE, Alt+F3 opens that menu. Not yet run on a real
  desktop.
- Display page: on Linux, no bits per colour or colour format (KDE's protocol doesn't send them, and reading them
  from the driver would mean opening `/dev/dri`). On Windows, no scale or variable refresh state, and a monitor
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
- On Windows: processor tuning and case-fan control.
- On Windows: the game overlay over games in exclusive fullscreen (Cinder draws it from outside the game), and FPS
  for web browsers (they draw from a helper program).
- CPU temperature and power on Windows (needs a kernel driver; see RELEASE_PLAN.md).

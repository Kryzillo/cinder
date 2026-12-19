# Support matrix

Only combinations Cinder has actually been run on are listed as tested. Everything else is untested, even when
the code is written for it. Last updated for **3.0.0-beta.13**.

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
| A tester's PC: Windows 11 Pro 24H2 (build 26100), Cinder beta.11 | AMD Ryzen 5 5600X, AMD Radeon RX 7800 XT (ASRock), AMD Software 26.12.1 (driver 32.0.32031.5009), Gigabyte B550 board | AMD graphics tuning from Cinder, then a test report (with `--self-test`) | Tuning passed: Cinder found all six controls (power limit, core clock, voltage, memory clock, fan curve, Zero RPM). The tester set power limit +15%, max core clock 2700 MHz, min core clock 590 MHz and max voltage 1100 mV, and the tune applied and is running. The window drew normally on the card (Vulkan, not safe mode); processor usage and clocks, memory and processes read; no CPU temperature or power, as expected on Windows. Failed: the card's own sensors. Cinder couldn't use AMD's sensor library, so it showed only Windows' basic readings (temperature, usage, clocks, fan speed, VRAM), with no hotspot or memory temperature, power or voltage. beta.11 doesn't log why; most likely its check for AMD's ID in that library never matched (see below), and beta.13 fixes that check, not yet run on the card. Also found: the report said tuning was Linux-only (fixed in beta.13). Not reported yet: re-applying at sign-in (beta.11 logs nothing when a tune applies) and whether AMD Software shows the same values. |

## Tested in virtual machines and containers

These ran the real program, but on virtual or simulated hardware: they show that Cinder starts, installs and
reads what's there, not that its readings are right on a real machine of that kind.

| Where | What was run | Result |
|---|---|---|
| Windows 11 Enterprise 26H2 (build 26300), Proxmox VM, 4 virtual cores, no graphics card (Microsoft's software renderer) | The installer GitHub builds (beta.7, on a Windows install without the Visual C++ runtime), installer (normal and silent), updating from beta.6 to beta.7 while open with window state kept, Start menu entries, open at sign-in after a reboot, every page, safe mode, single instance, window size remembered, test report, command-line options, uninstall, portable zip, 100%, 125% and 150% scaling | Pass after fixes in beta.3, beta.6 and beta.7 (End process button, window size, safe-mode shortcut, updating while Cinder runs, uninstall leftovers, GitHub's build needing the Visual C++ runtime). Processor, memory, drives, network and processes read; no GPU, CPU temperature or CPU power, as expected in a VM. |
| Same Windows VM, beta.9 (test builds, then GitHub's build) | Every page; the Network page and a speed test (854 Mbps down, 337 Mbps up, 15 ms ping); Appearance System, Light and Dark while switching Windows' app mode in Settings and through the registry; Report a bug (zip checked for names and addresses); copy and paste with other programs, Greek text included; window sizes down to the minimum; `--self-test`; GitHub's installer: silent install, `--self-test`, the window, silent uninstall (only settings left, as intended) | Pass after fixes: System appearance followed Windows one change late and the title bar could keep the old colours (Cinder now reads Windows' setting itself and sets the title bar again after a change); the addresses shown reordered every few seconds; copies never reached other programs; a word in the bug report's heading was taken for a user name. |
| Debian 12, Ubuntu 24.04, Fedora 45, Arch, openSUSE Tumbleweed, AlmaLinux 9.9 (containers, Xvfb, Mesa llvmpipe) | `--self-test`, install from the tarball, window open for 15 s in normal and safe mode, uninstall | Pass. |
| Debian 11 (container) | `install.sh` | Refuses with "Cinder needs a newer Linux: glibc 2.34 or later", as intended. |
| Background-service Setup script, with system commands stubbed (containers) | Ubuntu 22.04 with polkit 0.105, no systemd, Debian with `update-grub` working and failing, no AMD card | Pass: installs, refuses cleanly without systemd, never aborts on a boot-loader failure, and uninstalls everything. No real boot loader was changed. |
| Simulated sensor files (fake `/sys`) | Ryzen desktop (k10temp), Ryzen laptop with integrated graphics and battery, Ryzen AI 300, Intel graphics (i915 and xe), NVIDIA with a stand-in NVML library, a virtual machine, a laptop with two graphics cards | Pass: names, temperatures, power and the integrated/discrete split come out right. Real drivers may still differ. |

## Written but untested

These have code paths but have never been run on the real thing:

- **NVIDIA graphics cards** on Linux and Windows (NVML: temperature, power, clocks, fan, usage, VRAM, limit
  reasons). Only a stand-in library was used.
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
- **Intel graphics** on real Linux (i915 and xe) and Windows (Direct3D kernel counters).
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
- **The background service and tuning on any real machine running 3.0**, including the boot-option methods for
  update-grub (Debian, Ubuntu), rpm-ostree (Fedora Atomic, Bazzite), grubby (Fedora, RHEL) and kernelstub
  (Pop!_OS).
- **Display scaling above 150%**, and 150% chosen in Windows Settings (the VM only offers it through the registry).
- **Real thermal throttling** (beta.9's red temperatures): only shown with simulated readings. Linux reads
  Intel's throttle counters, the CPU's own limit (Intel) or 95 °C (Ryzen), and each NVMe drive's warning
  temperature; the GPU uses the driver's limit reasons.
- **Wi-Fi** on the Network page (signal strength, Linux); the PC above has Wi-Fi switched off.
- **Appearance set to System on a light desktop, and on other desktops** (GNOME, KDE elsewhere): Linux asks the
  desktop portal; so far only this PC's dark KDE desktop has answered.
- **Updating with a full set of real settings on Windows**: beta.6 to beta.7 was tried with saved window state
  only. On Linux, beta.4 to beta.6 over HW Stats with real settings, on the PC above.

## Known limits

- polkit older than 0.106 (Ubuntu 22.04 and its relatives) has no rules folder, so applying a tune asks for the
  password each time instead of once at Setup.
- On Arch and other systems without `update-grub`, rpm-ostree, grubby or kernelstub, the GPU tuning boot option
  has to be added by hand; the Tuning page shows the exact text.
- Case fans set to follow the GPU only follow the CPU with an NVIDIA card (NVIDIA's driver doesn't report its
  temperature where the background service reads it).
- Case fans are only read and controlled on Nuvoton (nct67xx) motherboard chips, not ITE or nct6687.
- On Windows, Command Prompt doesn't wait for Cinder's command-line options; use `start /wait cinder --self-test`.
- Network page on Windows: no link speed, Wi-Fi signal or router address yet.
- The speed test needs curl. Windows 10 (1803 and later), Windows 11 and SteamOS include it; a few minimal Linux
  installs don't. After several tests in a row Cloudflare turns tests away for a while; Cinder says so rather than showing a wrong figure.
- No red throttling temperature for the CPU or drives on Windows, because Windows gives Cinder no CPU or drive
  temperatures.
- On Windows the title bar is drawn from Windows' own, sometimes stale, idea of the theme. Cinder sets it again for
  a few seconds after a theme change, but a later settings change (a new wallpaper, say) can leave it in the other
  colour until the next theme change. The window's content is unaffected.
- On KDE Plasma, Cinder set to Light or Dark gives the title bar Breeze Light or Breeze Dark colours, whatever
  colour scheme the desktop uses; System keeps the desktop's own. On KDE with X11 the title bar always keeps the
  desktop's colours.
- On GNOME (Wayland), which doesn't draw title bars for apps, Cinder's own plain title bar stays dark grey in light
  mode too. Read from the code; not yet run on GNOME.
- With Appearance set to System, Cinder on Linux asks the desktop's settings portal for light or dark. Where no
  portal runs (some minimal window managers), it can't tell and stays dark; choose Light in Settings → Appearance
  there. Seen in a KWin session without a portal.

## Not supported

- 32-bit and ARM computers, macOS.
- Tuning on Windows for NVIDIA and Intel graphics cards and for processors; case-fan control and the in-game
  overlay on Windows.
- CPU temperature and power on Windows (needs a kernel driver; see RELEASE_PLAN.md).

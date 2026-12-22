# Changelog

Version numbers: while Cinder is in beta they read **Beta 0.N.P**, where N is the number of the beta release and P
counts changes made between releases. The betas before this one were numbered 3.0.0-beta.N.

## Beta 0.19.2

- Windows: the game overlay now shows **FPS**, the frame time and the frame-time graph, for the program in front.
  Cinder still puts nothing inside the game: it counts the frames Windows itself records (the way Intel's PresentMon
  does). Windows only shares those records with accounts in its Performance Log Users group, so the Game overlay page
  has an **Allow FPS…** button: one Windows permission prompt, then sign out and back in once. Programs you run can
  then read Windows' performance records too, and the account stays in that group until you take it out (uninstalling
  Cinder doesn't).
  - Web browsers show a dash: they draw from a helper program, not the one that owns the window.
  - Tried on a virtual machine without a graphics card, counting Cinder's own window (Direct3D 12). Not yet tried
    with a real game, or with Vulkan and OpenGL games.
- **Check for updates**: a button in Settings → About asks GitHub for the newest release when
  you click it. If there is a newer one, the button becomes **Get Beta …** and opens its download page. Cinder never checks by itself, and nothing about your PC
  is sent.

## Beta 0.19.1

- Windows: a **Game overlay**. Design it on the new Game overlay page with a live preview, as on Linux: which lines and
  readings it shows and in what order, any sensor Cinder reads, where it sits, vertical or horizontal, text size,
  background, rounded corners, text outline and colours. Turn it on at the top of the page; Alt+Shift+F9 hides and
  shows it while you play. Cinder draws it in a window above the game and puts nothing inside the game, so:
  - it shows over games in borderless or windowed mode, not over a game in exclusive fullscreen;
  - it has no FPS or frame-time lines (the Linux overlay keeps them);
  - Cinder has to be running (it can be minimized).
  Only tried on a virtual machine without a graphics card so far, over the desktop, not over a real game.
- Windows: Settings now says what turning NVIDIA tuning off really does there (it sets the card back to stock).
- Published as a full release instead of a pre-release. Cinder is still in beta.

## Beta 0.19.0

Fixes from checking Intel, AMD and NVIDIA hardware support on Linux and Windows. Not yet run on a real Intel graphics
card, AMD processor or NVIDIA card.

- Intel graphics on Windows: temperature, power, voltage, clocks, fan speed and memory temperature, read through Intel's
  own driver (Arc, and integrated graphics where the driver shares them). Before, Cinder only showed what Windows
  reports.
- Intel Arc on Linux: the temperature now shows with the i915 driver, and power, voltage and the power limit with the xe
  driver.
- Processor tuning on Linux: on processors with favoured cores that clock higher than the rest, applying a tune no longer
  holds those cores down to the first core's speed.
- AMD processors on Linux: Tuning → Processor now has a Core boost switch, and says that power limits are set in the BIOS
  instead of showing a switch that couldn't work.
- A PC with an AMD processor's integrated graphics and an NVIDIA or Intel card: Cinder no longer offers to tune the
  integrated graphics in place of the card (Linux).
- Case fans that follow the GPU now work with NVIDIA and Intel cards on Linux. Before, they ran at 100% all the time.
  With several cards they follow the hottest.
- Tuning only the processor or case fans on a PC without an AMD card no longer reports "no AMD GPU with overdrive found".
- Windows: after a crash or freeze with a GPU tune, clocks and voltage now stay at stock even if Cinder (or NVIDIA
  tuning's task) didn't get to run before the next restart. Cinder now also checks Windows' own record of unexpected
  shutdowns; before, one normal restart after the crash was enough for the crashing tune to come back.
- NVIDIA tuning (alpha): if the driver refuses a fan speed, the fan curve hands the fans back to the card and keeps
  trying for half a minute instead of stopping until the next Apply, and Cinder only says the fans were handed back
  when the card took them. On Windows, the background task restarts itself if the driver stops answering altogether.
- NVIDIA tuning (alpha): a tune now stays with the card it was made for. With two NVIDIA cards, or after swapping
  the card, Cinder no longer applies the saved tune to the other card; Tuning → Graphics says so and offers to start
  a new tune for the card shown.
- Windows: after a graphics driver update without a restart, Cinder opens NVIDIA's or Intel's driver again by
  itself when the temperature goes blank, and NVIDIA tuning's task restarts itself when it no longer finds the card.
- NVIDIA tuning on Windows: uninstalling Cinder, or turning NVIDIA tuning off, now sets the power limit and clock
  offsets of every NVIDIA card back to stock instead of leaving them until the next restart.
- NVIDIA tuning: with another graphics card picked in Settings, Tuning now says so instead of blaming the driver
  (Windows) or saying only Radeon cards can be tuned (Linux), and switching NVIDIA tuning off and on in that state
  really turns the saved tune back on.
- NVIDIA tuning on Windows: on a second Windows account, Tuning says the background task belongs to another
  account and offers to move it, instead of an Apply that never answers.
- Windows: Apply no longer says "GPU tune applied" when the AMD part worked but NVIDIA tuning's task didn't answer.
- NVIDIA tuning on Linux: Apply no longer waits 30 seconds when the NVIDIA card can't be reached; the wait is kept
  for the service's first start after the PC boots, while the driver may still be loading.
- NVIDIA tuning: a driver that reports a wrong minimum for a clock offset still gets its slider (from zero up), and
  an offset the driver can't report back no longer shows the tune as drifted.
- Linux: a Radeon card is found for tuning even when a Ryzen's built-in graphics have as much memory or more, or a
  dock's display driver is loaded. Case fans on a GPU curve follow the graphics card, not the Ryzen's own graphics.
- Linux: Stock settings turns Core boost back on in the session where you updated from an older beta.
- Linux: an Intel Arc card's fan on the Sensors page no longer reads 0 RPM.
- Intel graphics on Windows: GPU power now has its row on the Sensors page and in the test report.
- Windows: Intel's AI Boost (NPU) is no longer offered as a graphics card.
- Memory: with XMP or EXPO on, the speed reads "6000 MT/s", not "6000 MT/s now · rated 4800 MT/s".
- Linux: the background service changed, so Cinder asks you to click Set up… (your password) once more.

## 3.0.0-beta.18

- Drives page and System page: each NVMe drive shows its PCIe link, such as "PCIe 4.0 ×4", and says so when it runs
  slower than it can ("PCIe 4.0 ×4 · running at 3.0 ×4 now"), usually because of the slot it's in. SATA and USB
  drives have no line.
- System page: Motherboard, Memory and Storage are now separate cards. Memory lists how many slots are used and, for
  each module, its name, slot, size, type, speed now (and rated speed when it runs slower), ranks and, where the PC
  reports it, voltage, plus the temperature of the hottest memory sensor. On Linux temperature needs modules with a
  sensor the kernel can read (spd5118 on DDR5, jc42 on some DDR4), and common voltages like 1.2 V and 1.1 V are left
  out because Linux rounds them to "1". Windows doesn't show memory temperature. Serial numbers are never read.
- NVIDIA tuning (alpha, Linux and Windows): power limit, core and memory clock offsets and a fan curve. It's off until
  you turn on NVIDIA tuning (alpha) in Settings. **It's new and hasn't been tried on a real NVIDIA card yet: it may
  have bugs, and a bad setting can crash or freeze your PC, so start with small changes.** After a crash the clock
  offsets stay at stock until you apply the tune again (Apply full tune at the top of the Overview page). On Windows
  the Tuning page sets up a small background task, and turning the switch off removes it; Windows asks for permission
  each time, and again after an update.
- Linux: a crash within seconds of applying a tune should no longer go unnoticed at the next start: Cinder now makes
  sure its crash marker is on the disk before it changes anything.
- Linux: the background service changed, so Cinder asks you to click Set up… (your password) once more.

## 3.0.0-beta.17

- Tuning (Linux): opening the Tuning page no longer changes the GPU fan curve by itself. Some RDNA3 cards without a
  custom curve report every point as 0 °C 0 %; Cinder turned that into a flat curve at about 15% that the next Apply
  saved, so the fan stayed slow under load. The editor now starts from Cinder's default curve and nothing is saved
  until you change it. If you clicked Apply on the Tuning page in an earlier beta, for anything (even only CPU or case
  fans), check the GPU fan curve on Tuning → Graphics: if it's a flat line near the bottom, click Stock settings and
  Apply (this also resets the GPU's clocks and power), or drag the right-most point up first, then the others from
  right to left, and Apply.
- Tune guard (Linux): after a GPU reset, which an unstable clock or voltage setting usually causes, the guard no
  longer puts those settings straight back. Clocks and voltage stay at stock until you apply the tune again; fans,
  power limit and the rest are still restored.
- After a crash or power cut with a GPU tune, clocks and voltage now stay at stock until you apply the tune again
  (Apply full tune at the top of the Overview page), on Linux and Windows. Before, they came back by
  themselves after the next normal shutdown, so a tune that crashed the PC could keep crashing it.
- Linux: the background service changed, so Cinder asks you to click Set up… (your password) once more; the crash and
  GPU-reset fixes only work after that.

## 3.0.0-beta.16

- The sidebar is grouped: **Monitor** (Overview, Performance, Processes, Sensors, Network), **Hardware** (System,
  Display, Drives) and **Tools** (Tuning, Game overlay), with Settings at the bottom as before. Ctrl+1 onwards follow
  the new order: on Linux Drives is now Ctrl+8, Tuning Ctrl+9 and Game overlay has no number key. In a short or
  narrow window the section names become thin lines, or are left out, so Settings stays visible.
- The taskbar and app menu show the new ember logo after an update, without signing out: installing now tells KDE
  and GNOME that the icon changed (before, Plasma kept the old icon until you signed out), and the Windows installer
  tells Explorer to refresh its icons.

## 3.0.0-beta.15

- New Drives page, below Display in the sidebar: one card per drive with its size, kind (NVMe SSD, SATA SSD, hard
  drive, USB drive, SD card), temperature (red with an (i) past the drive's own warning point; none for spinning
  hard drives, so they can still spin down), read and write speed now, each partition with its filesystem, where
  it's mounted and how full it is (drive letters on Windows), and how many Steam games are on it. Overview's Disk
  card has an "All drives" link to it. A drive plugged in after Cinder starts shows up once Cinder is restarted. On
  Linux it has no Ctrl+number shortcut: Ctrl+1–9 are taken and Ctrl+0 resets the zoom.
- Format… moved from the System page to the Drives page, beside each drive that may be formatted. Drives that can't
  be formatted now say why ("The running system uses it", "Windows runs from it", "It has more than one drive
  letter"…). The warning, typing ERASE on Linux and Windows' own Format window are unchanged.
- Cinder's own tests no longer write to your log, settings or recordings: building and testing Cinder on a PC that
  runs it had been adding lines to that PC's `cinder.log`, which test reports include.

## 3.0.0-beta.14

- Linux: Cinder draws its own title bar, in its own light or dark colours, as part of the page header, with no app
  icon in it. Minimize, Maximize and Close sit at the right end of the header; drag the top of the window to move
  it, double-click there to maximize, and drag an edge or corner to resize. KDE's own title bar is gone, and with
  it the window's shadow and the right-click window menu (Alt+F3 still opens that menu on KDE). Windows keeps its
  own title bar. So far only seen in screenshots, not yet on a real desktop.
- New logo: a pulse in ember colours on a dark purple tile, in the sidebar and as the app's icon.
- Overview: Cooling, Disk and Network are separate cards. Disk lists every drive with its read and write speed and
  its temperature (drive temperatures moved here from Temperatures). Network shows the busiest connection: Wi-Fi or
  Ethernet, its link speed, the adapter's name and download and upload speed. The Power card's graph is drawn in
  Total power's colour from the Performance page.
- Spinning hard drives show no temperature, so Cinder never keeps them from spinning down (asking for it can restart
  their spin-down timer). On Linux, NVMe drives report theirs; SATA drives only when the `drivetemp` module is
  loaded. Windows now reads drive temperatures too, so a drive past its own warning temperature turns red there as
  well; not yet seen on a real Windows PC.
- Windows: drives are listed by model and size ("Samsung SSD 980 PRO 2TB · 2,000 GB"), one per physical drive,
  instead of by drive letter.
- Network: the adapter's name (like "Realtek RTL8125 2.5GbE") shows beside the connection, and link speeds read like
  on the box ("2.5 Gb/s"). On Linux, Wi-Fi shows its current rate. On Windows, the Network page now shows link speed
  and the router's address, and tells Wi-Fi from wired by what Windows says rather than by the adapter's name.
- New Display page, and a Displays box on the System page: each connected monitor's name, maker, size, native
  resolution, refresh range, variable refresh (FreeSync, HDMI VRR), HDR and colour support, read from the
  description the monitor sends (its EDID); and how it's running now: port, current mode, HDR on or off, plus scale
  and variable refresh on KDE Plasma, and bits per colour and colour format on Windows. Linux reads the kernel's
  files and, on KDE Plasma, what the desktop says; Cinder never opens the graphics card itself. Monitor serial
  numbers are never shown, copied or put in reports. Copy system info and test reports list the monitors too. Not
  yet looked at with real monitors in the running app; please tell me if yours looks wrong.
- Format a drive from the System page: a Format… button sits beside each drive that holds nothing your system uses.
  The dialog starts with a big red warning that formatting deletes everything on the drive, and lists what's on it,
  Steam libraries included. On Linux you pick exFAT or ext4 and a name, type ERASE, and the system's disk service
  (UDisks2) erases the drive and makes one new partition; it may ask for your password. Cinder never offers the
  drive Linux runs from, drives with mounted system partitions, swap, LVM, LUKS encryption, RAID or ZFS, drives Linux
  mounts at startup (/etc/fstab) or boots from, a Btrfs or bcachefs in use, or the drive Cinder runs from, and checks
  the drive is still the same one right before. On Windows the warning is followed by Windows' own Format window,
  where you choose the file system and press Start; only for a drive with one drive letter, and never C: or the drive
  Cinder runs from. The dialog's red button waits a moment before it can be pressed, so a double-click on Format…
  can't skip the warning. Not yet tried on a real drive on either system: only try it on an empty USB stick you
  don't need.
- Keyboard: Ctrl+1 onwards switch pages in sidebar order (Ctrl+1–9 on Linux, where the new Display page is the
  ninth) and Ctrl+Comma opens Settings, on both systems.
- Test reports list each drive (model, size, speeds, temperature), network adapter (type, model, link speed) and
  monitor, with no serial numbers, names or addresses.

## 3.0.0-beta.13

- Windows: Cinder never found AMD Radeon cards in AMD's sensor library, most likely because the library writes
  AMD's ID as 1002 rather than hex 0x1002. Since beta.1 these cards showed only Windows' basic readings, and
  Cinder said AMD Software was missing. They should now read the card's own sensors: temperatures (hotspot and
  memory too, on cards that have them), clocks, fan, power, voltage and memory-controller load, with Windows'
  basic readings kept for anything the library doesn't give. Not yet confirmed on a real card. Found from a
  tester's report.
- Windows: if AMD's sensor library still gives nothing, `cinder.log` should say which step failed (numbers only),
  and the System page says a test report shows why instead of only asking for AMD Software. Every tune applied,
  from Apply or at sign-in, should now be logged too. Neither log has run on a real card yet.
- Windows: the System page and test reports no longer say tuning is Linux-only (Windows has experimental AMD
  graphics tuning); case fans and processor tuning still are. The Tuning page's note no longer says it's untested
  on real cards.

## 3.0.0-beta.12

- Windows: Settings → Graphics tuning no longer says it's untested on real cards. A tester's tune applied and is
  running on a Radeon RX 7800 XT.

## 3.0.0-beta.11

- Disabled buttons are readable again. In beta.10 their label faded almost to nothing: Save bug report before you
  type, "Waiting for your password…", Apply while a tune is being applied, and "Testing…". They now show a dimmed
  label with no coloured fill.
- Overview: a long fan name is cut short with "…" so its speed always shows, and the cooling columns no longer move
  when a fan reaches 100%.
- KDE Plasma (Wayland): with Cinder set to Light or Dark, the title bar always uses Breeze Light or Breeze Dark, so it
  matches the window as soon as the desktop's theme changes, and on desktops with dark title bars over light windows.
- The keyboard focus ring in the sidebar follows the bigger bubble.

## 3.0.0-beta.10

- No more violet: buttons, switches and sliders are black or white (the opposite of the window), highlights are grey,
  and the logo is grey. The processor stays blue; the graphics card wears its maker's colour: red for AMD, green for
  NVIDIA, teal for Intel (Intel's own blue would look like the processor's).
- Overview: memory and swap, with a 3-minute chart, moved up beside temperatures and power; cooling moved down beside
  disk and network, with the fans in columns.
- Sidebar: the page you're on and the one under the pointer get a slightly bigger bubble.
- KDE Plasma (Wayland): the title bar follows Cinder's Light or Dark setting. It used to stay in the desktop's colours.
- Button and option labels use their intended colours: white on red for warnings, grey for quieter buttons and
  unselected options until you point at them. They were always drawn in the plain text colour.

## 3.0.0-beta.9

- New look: a violet accent, the Geist typeface, fewer text sizes, a darker dark mode and brighter chart colours.
- Light mode, and a System setting that follows the desktop's light or dark choice (Settings → Appearance).
- Overview: Processor and Graphics come first, then temperatures, cooling and a smaller power card, then memory,
  disk and network together at the bottom. A temperature turns red only while that part is thermal throttling, with an (i)
  that explains the likely causes. The GPU's memory temperature moved from its card to Temperatures.
- New Network page: a speed test with Cloudflare's speed test server (only when you start it; six connections at
  once, up to about 800 MB on a gigabit line), live traffic, and each adapter's address, router and link speed
  (Wi-Fi signal on Linux).
- Settings sits at the bottom of the sidebar. The selected page is no longer drawn in colour, and focus rings only
  appear when you move around with the keyboard, not after a click.
- Settings → Report a bug: describe the problem and Cinder saves it with a test report on your Desktop, or fills in
  a GitHub issue for you to check and submit. About links to GitHub, the releases and the issues.
- Copy buttons ("Copy system info", the Game overlay launch option) and Ctrl+C / Ctrl+V now work with other
  programs. Before, the build left out the system clipboard, so copies stayed inside Cinder.
- Test reports keep clock speeds written like `5800X3D@4.7GHz` (they were taken for e-mail addresses) and default
  account names like `deck` or `User`, which identify nobody; real names, e-mail and MAC addresses are still removed.

## 3.0.0-beta.8

- Windows, experimental: tuning for AMD Radeon graphics cards (RX 5000 and newer) through AMD's own driver library.
  Power limit, max and min core clock, voltage, max memory clock, a 5-point fan curve and Zero RPM. Off until you
  turn on Settings → Graphics tuning. The tune is applied again when Cinder starts at sign-in; after a crash only
  the fan curve and power limit are, and Cinder says so. Not yet tried on a real AMD card.
- The self-test and test reports say which AMD tuning controls the card offers (read only).
- Linux: the background service changed, so Cinder asks you to click Set up… (your password) once more.

## 3.0.0-beta.7

- Windows: the official build starts on PCs without Microsoft's Visual C++ runtime. Beta.6's GitHub build needed
  it and closed straight away on a fresh Windows install; the runtime is now built into cinder.exe.

## 3.0.0-beta.6

- Windows: installing an update while Cinder is open closes it first (it used to fail with "Access is denied");
  the window size, position and maximized state are remembered again (on Linux too); a shrunk window stays above
  the taskbar; no error text when another program stops reading Cinder's output.
- PCs without sensors: no "Now / Max" headers over an empty temperature list, no empty power bar, no GPU alert
  without a graphics card, no blank Motherboard row.

## 3.0.0-beta.5

- Moving from HW Stats: your settings and GPU tune are copied over even if a Cinder settings folder already exists
  (for example after running `--self-test` first).

## 3.0.0-beta.4

- Small windows (down to 760×520, or smaller on a small scaled screen): the Game overlay preview moves above its
  settings instead of overlapping them, the Total power card no longer overprints its labels, and the sidebar
  status hides rather than covering the page list.
- NVIDIA and Intel cards no longer show empty "Memory temp" and "Core voltage" rows; long process names end in "…".

## 3.0.0-beta.3

Fixes from the second round of testing (Windows 11, seven Linux distributions, simulated Ryzen, Intel and NVIDIA
hardware).

- Windows: the End process button works; the window fits small and scaled screens (it could open with its close
  button off-screen); the "Cinder (safe mode)" shortcut also works while Cinder is running; `--self-test > file`
  writes to the file; uninstalling removes logs and window state (settings stay for a reinstall); no license page
  in the installer; options that can't work on Windows (CPU temperature alert, tune alerts) are hidden.
- Linux: Setup works on Ubuntu 22.04-based systems (Mint, Pop!_OS, Zorin) and with Ubuntu's default file
  permissions; it refuses cleanly without systemd; a failed boot-loader update no longer stops it; the boot option
  is only added for AMD graphics cards, and the setup banner no longer comes back on Ryzen laptops. Ryzen AI 300
  graphics are counted as integrated. Starting without a desktop no longer turns safe mode on. Runs on glibc 2.34
  (RHEL, Alma and Rocky 9). Clearer NVIDIA and virtual machine messages, tidier processor names.
- Everywhere: charts never go below zero, cards that never get data say so, units no longer follow a "—", long fan
  names end in "…" instead of overlapping, each page keeps its own scroll position and search, overlay labels you
  typed are left out of test reports.

## 3.0.0-beta.2

Fixes from the first round of beta testing.

- Windows: libraries load only from System32 (a portable copy in Downloads can't be tricked into running a planted
  DLL or program); drive volume labels are no longer shown; the uninstaller only closes its own copy of Cinder.
- Test reports: no crash on names with accents or emoji next to an e-mail address; Windows names are removed in any
  letter case and path style; fan and preset names you typed are left out. "Copy system info" is scrubbed too.
- Linux background service: case fans you set run at full speed if no temperature can be read, and a hung service is
  restarted while the motherboard takes the fans back. Click Set up once more to update it.
- Settings descriptions no longer run under the controls; charts show a sensible scale for steady readings and
  "Waiting for data…" at start; PCs without a graphics card, fan or temperature sensor get a short note instead of
  rows of dashes; NVIDIA and Intel cards show one "GPU" temperature; unplugged motherboard inputs read
  "Not connected"; plainer messages on the Tuning and Game overlay pages.

## 3.0.0-beta.1

HW Stats is now **Cinder**, and runs on Windows as well as Linux.

- **Windows 10 and 11** (x64): monitoring of the processor, memory, drives, network, processes and graphics
  cards, with an installer (no administrator rights needed) and a portable zip. Tuning, fan control and the
  in-game overlay are Linux-only for now. Windows doesn't share CPU temperature and power without a kernel
  driver, so those are shown as unavailable.
- **More hardware on Linux**: AMD Ryzen temperatures (k10temp and zenpower), NVIDIA cards through the NVIDIA
  driver's NVML library, Intel graphics (i915 and xe), integrated graphics, laptops on battery, and a graphics
  card picker for computers with more than one.
- **Safe mode**: `--safe-mode`, or automatic after a failed start, draws in software and leaves out graphics
  driver libraries.
- **Test reports**: Settings → Troubleshooting → Create test report saves a zip with hardware details, logs and
  crash reports to the Desktop, with personal details removed. Nothing is ever uploaded.
- `--self-test` checks that sensors can be read and prints PASS or FAIL.
- Linux installer: `./install.sh` or the Install button. The background service moved to `cinder.service`;
  click Set up once to move over from HW Stats. Settings are carried over automatically.
- Any CPU vendor's frequency driver for CPU tuning (intel_pstate, amd-pstate, acpi-cpufreq), and the overdrive
  boot option on more distributions (GRUB, rpm-ostree, grubby, kernelstub).

## 2.3.0

Last HW Stats release (SteamOS only).

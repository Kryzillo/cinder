# Cinder

Cinder is a hardware monitor and tuner for Linux and Windows. It shows what your PC is doing right now and over the
last hour, lets you design your own in-game overlay, and can tune your graphics card, processor and case fans.

It is a native program written in Rust. It uses less than 200 MB of RAM, needs no account, and connects to nothing
unless you click a button that says it will (see [Privacy](#privacy)).

**Status: beta.** Much of it has only run on a few PCs. [SUPPORT_MATRIX.md](SUPPORT_MATRIX.md) lists what has
actually been tested, and [TESTING.md](TESTING.md) says how to try it and report problems.

- [What works where](#what-works-where)
- [Features](#features)
- [Download](#download)
- [Command line](#command-line)
- [Privacy](#privacy)
- [Building](#building)
- [How it's put together](#how-its-put-together)
- [License](#license)

## What works where

| | Linux | Windows 10 and 11 |
|---|---|---|
| Graphics card readings (AMD, NVIDIA, Intel) | Yes | Yes |
| Processor usage and clocks (AMD, Intel) | Yes | Yes |
| Processor temperature and power | Yes (power needs the [background service](#tuning) on most PCs) | No: on Windows they can only be read through a kernel driver, and Cinder doesn't install one |
| Motherboard sensors and case-fan speeds | Yes | No |
| Memory, drives, network, displays, processes | Yes | Yes |
| Game overlay | Yes, drawn by [MangoHud](https://github.com/flightlessmango/MangoHud) | Yes, in Cinder's own window above the game |
| Tuning AMD Radeon graphics cards | Yes | Experimental, off by default |
| Tuning NVIDIA graphics cards | Alpha, off by default | Alpha, off by default |
| Tuning Intel graphics cards | No | No |
| Tuning the processor | Yes | No |
| Controlling case fans | Yes, on boards with a Nuvoton fan chip (`nct6775`) | No |

**Experimental** means it has worked on one tester's card. **Alpha** means it has not run on a real card yet. Both
stay off until you turn them on in Settings.

## Features

Cinder is organised as pages in a sidebar. Each heading below is one page, followed by the features that work
across pages. Readings your PC doesn't report are left out or shown as a dash.

### Overview

Everything important on one page:

- **Processor**: temperature, usage, power and clock, with the busiest thread, the fastest core and a load bar for
  every thread (grouped into P-cores and E-cores on Linux).
- **Graphics card**: temperature (hotspot where the card has one), usage, power, core and VRAM clocks, VRAM (the
  card's own memory) used and core voltage. Power is shown against the card's power cap on Linux, and on NVIDIA
  cards on Windows.
- A label names what is holding the graphics card back (power, current or temperature) on NVIDIA cards, on AMD
  RX 7000 and newer under Linux, and on Intel cards under Windows.
- **Temperatures**, **Memory** (RAM and swap), **Power** (total, split into processor and graphics card),
  **Cooling**, **Disk** (each drive's temperature and read and write speed) and **Network** (link speed, download
  and upload). Cooling shows the graphics card's fan, and case fans on boards with a Nuvoton `nct6775` fan chip;
  other boards' fans are on the Sensors page.
- Highest and average values since Cinder started, with a **Reset peaks** button.
- A temperature turns red and explains itself when a drive, the graphics card (where its driver says why it is
  limited) or, on Linux, the processor is slowing down to cool off.
- On Linux, a laptop's graphics card that has gone to sleep is left asleep; Cinder doesn't wake it to read it.

### Performance

- Graphs of power, temperature, usage, clocks, memory, disk and network over the last 1, 5, 15 or 60 minutes, plus a
  graph for every fan.
- Hover a graph to read every line's value at that moment.
- Up to one hour of history is kept while Cinder is open.

### Processes

- Every program with its processor share, memory, graphics card use and VRAM. On Linux, graphics card use and VRAM
  are shown only for programs running under your own account, and only where the driver reports them per program
  (AMD's and Intel's i915 do; NVIDIA's doesn't).
- Sort by any column and search by name or process number.
- End a program running under your own account. It is asked to quit, not forced.

### Sensors

- **Linux**: every sensor the system has, grouped by chip: temperatures, fans, voltages, currents and power from the
  processor, graphics card, motherboard, NVMe drives, Wi-Fi, battery and more.
- **Windows**: the processor's usage and clock, memory, and the graphics card's readings.
- Each sensor shows its lowest and highest value since Cinder started. Search by sensor or chip name. Motherboard
  inputs with nothing plugged in are marked as not connected.

### Network

- The connection in use: adapter, Wi-Fi or Ethernet, link speed, addresses, router, data received and sent, and (on
  Linux) Wi-Fi signal strength.
- A list of all adapters when there is more than one, and a live graph of download and upload across all of them.
- A **speed test** against Cloudflare for download, upload, ping and jitter. It runs only when you click Start, and
  uses up to about 800 MB of data on a gigabit line.

### System

- What is in the PC: processor, graphics card (driver, VRAM, PCI IDs, other cards installed), motherboard and BIOS,
  memory, storage, operating system and displays.
- **Memory modules** one by one: maker and part number, slot, size, type, rank and speed, with a flag on a module
  running below its rated speed (XMP or EXPO not turned on). Windows also shows each module's voltage.
- Linux adds more: the P-core and E-core split, maximum boost clock, thermal throttle count, the graphics card's
  PCIe link and VBIOS, memory temperature and the desktop environment.
- **Copy system info** and **Create test report** for bug reports (see [Privacy](#privacy)).

### Display

- For each monitor, what it can do, read from the monitor itself: maker, model, size, native resolution, refresh
  range, variable refresh (FreeSync and HDMI VRR), HDR formats and brightness, colour depth, and its fastest HDMI
  link and HDMI features.
- What the connection is doing now: the port, and the resolution and refresh rate in use (on Linux these two need a
  Wayland session). Windows adds whether HDR is on, bits per colour and colour format; KDE Plasma on Wayland adds
  scale, HDR and variable refresh state.
- This page only reads. It changes no display settings, and never shows, saves or reports a monitor's serial number.

### Drives

- Each drive's model, size, kind (NVMe, SATA SSD, hard drive, USB, SD card), temperature, read and write speed, and
  the PCIe link of NVMe drives. Hard drives aren't asked for a temperature, so they can stay spun down.
- Partitions with space used (drive letters on Windows), and how many Steam games are on each drive.
- **Format a spare drive.** On Linux Cinder erases the drive and makes one exFAT or ext4 partition through the
  system's disk service; on Windows it opens Windows' own Format window. Drives the system is using can't be chosen,
  the dialog lists everything that would be lost, and on Linux you have to type ERASE.
- Drives are found when Cinder starts: restart it to see one plugged in afterwards.

### Game overlay

Design an overlay with a live preview of your screen, then show it over your games.

- **Lines**: graphics card, processor, VRAM, RAM, FPS, frame-time graph, load per processor thread, resolution,
  graphics card name and time of day. Each line can be switched on or off and moved up or down.
- **Extra readings** on a line: graphics card temperatures, fan, clock, power and voltage; processor clock; VRAM
  clock; swap; frame time.
- **Any sensor** from the Sensors page as its own line, with your own label.
- **Layout and look**: eight positions plus a pixel offset, vertical or horizontal, readings per line, text size,
  background opacity, rounded corners, text outline and eight colours.

**On Linux** the overlay is drawn by MangoHud, which has to be installed; Cinder writes MangoHud's settings files
for you.

- In Steam's Game Mode (Steam Deck, SteamOS), pick which of the four levels of Steam's Performance Overlay shows
  your layout. On a normal desktop, put `mangohud %command%` in the game's Launch Options in Steam.
- A MangoHud config you already had is kept as a `.bak` copy, not overwritten. **Remove** deletes Cinder's files so
  Steam's own layouts come back.
- Linux also has lines for processor power, total power, and the graphics API and Proton versions, and extra
  readings for processor temperature and the game's memory.

**On Windows** Cinder draws the overlay in its own window on top of the game and puts nothing inside the game.

- **Alt+Shift+F9** hides and shows it. Cinder has to stay open (it can be minimized), and the overlay updates once a
  second.
- It works over borderless and windowed games. A game in exclusive fullscreen covers it.
- FPS is counted for the game in front: Direct3D 9 to 12, Vulkan and OpenGL games, including Microsoft Store games.
  It needs a one-time permission (the page explains it) and signing out and back in.

### Tuning

All changes are a draft until you click **Apply**.

**Background service** (Linux)

- Set up from inside the app with one password prompt; it needs systemd. It applies your tune at every boot, runs
  the fan curves and reads processor power.
- Every 10 seconds it checks that your AMD graphics card and processor settings are still in place, and applies
  them again if the driver dropped them (after sleep, for example).
- For AMD graphics cards, setup also adds a kernel boot option that unlocks tuning, and the PC has to be restarted
  once. Where Cinder can't add it (Arch, for example), the Tuning page says how to add it by hand.

**Graphics card**

| | Linux | Windows |
|---|---|---|
| **AMD Radeon** | Power limit, maximum core and VRAM clock, voltage offset, power profile, fan curve, Zero RPM and minimum fan speed | Experimental, through AMD's driver: power limit, maximum and minimum core clock, VRAM clock, voltage, fan curve and Zero RPM |
| **NVIDIA** (alpha) | Power limit, core and VRAM clock offsets, fan curve | The same, through a background task set up with one permission prompt |
| **Intel** | Not tunable | Not tunable |

- Save graphics card settings as named **presets**. Loading a preset or **Stock** (the manufacturer's settings)
  fills the editor; click Apply to put it on the card.
- Every graphics card value is kept inside the range the card itself reports.
- If the PC crashes or loses power after a change, the graphics card's clocks and voltage stay at stock afterwards
  until you apply the tune again. Power limits, fans and processor settings are still applied.
- An NVIDIA fan curve goes to full speed at 90 °C or if the temperature can't be read, and gives the fans back to
  the card if the driver reports an error.
- On Windows there is no service. An AMD tune is applied when Cinder starts, so turn on Open at login to keep it;
  an NVIDIA tune is applied at sign-in and after sleep by its background task.

**Processor** (Linux)

- Power limits (sustained and boost, 25 to 300 W) on Intel processors.
- Turbo Boost or Core boost on or off, a maximum clock (separate for P-cores and E-cores) and the energy
  preference, on Intel and AMD processors.

**Case fans** (Linux, boards with a Nuvoton `nct6775` fan chip)

- Each fan header can follow the motherboard, run at a fixed speed, or follow a curve on the processor's
  temperature, the graphics card's, or whichever is hotter. Headers can be renamed.
- Fans you control go to full speed if the processor or graphics card reaches 90 °C, or if a temperature their
  curve follows can't be read. They go back to the motherboard's control when the background service stops.

### Alerts and recordings

- **Alerts**: a desktop notification when the graphics card (and on Linux the processor) passes a temperature you
  set, and on Linux when the driver dropped your tune and Cinder applied it again.
- **Recordings**: click **Record** (Ctrl+R) to save every reading to a CSV file in `Documents/Cinder`.

### Settings, updates and shortcuts

- Light, dark or the system's appearance; Celsius or Fahrenheit; readings every 0.5, 1 or 2 seconds; open at login.
- Choose which graphics card to show on a PC with more than one.
- **Check for updates**: asks GitHub for the newest release when you click it. If there is one, the button becomes
  **Get Beta …**, which opens its download page.
- **Report a bug**, **Create test report** and **Open GitHub issue**: see [Privacy](#privacy).
- **Safe mode** is for when Cinder won't start or draws wrongly: it draws without the graphics card and doesn't
  load the graphics drivers' libraries, so graphics card tuning and some readings are missing. Cinder switches to
  it by itself if it crashed while starting, and stays in it until you click **Try normal mode**.
- Keyboard shortcuts: Ctrl+1 to Ctrl+9 for the first nine pages in the sidebar, Ctrl+Comma for Settings, Ctrl+R to
  record, Ctrl+Q to quit.
- Starting Cinder twice brings the open window to the front.

## Download

**Latest: Beta 0.19.2**

| | |
|---|---|
| **Windows 10/11** (x64) | [Installer](https://github.com/Kryzillo/cinder/releases/download/v0.19.2/Cinder-0.19.2-Setup-x64.exe) · [Portable zip](https://github.com/Kryzillo/cinder/releases/download/v0.19.2/Cinder-0.19.2-windows-x64-portable.zip) |
| **Linux** (x86-64) | [Cinder-0.19.2-linux-x86_64.tar.gz](https://github.com/Kryzillo/cinder/releases/download/v0.19.2/Cinder-0.19.2-linux-x86_64.tar.gz): extract it, open `cinder` and click Install (or run `./install.sh`) |

- **Linux** needs glibc 2.34 or newer. That means Ubuntu 22.04, Debian 12, Fedora 35, RHEL 9 or SteamOS 3.5, or any
  later version of those. The speed test and the update check use the system's `curl`, and alerts use `notify-send`;
  without them those features say so and do nothing.
- **Windows** needs Windows 10 version 1809 or newer. The installer needs no administrator rights. It isn't
  code-signed yet, so Windows may warn about an unknown publisher.
- **To remove Cinder**: on Linux use Uninstall in Settings (or `cinder --uninstall`), which also removes the
  background service and the boot option it added; on Windows use Settings → Apps. Your settings are left in place.

[Checksums](https://github.com/Kryzillo/cinder/releases/download/v0.19.2/SHA256SUMS.txt) ·
[What's new](CHANGELOG.md) · [All releases](https://github.com/Kryzillo/cinder/releases)

## Command line

```
cinder                 open the app
cinder --safe-mode     start in safe mode (see Settings, updates and shortcuts)
cinder --self-test     find the hardware, take a few readings and check them; prints PASS or FAIL (exit code 0 or 1)
cinder --install       (Linux) add to the app menu and start at login
cinder --uninstall     (Linux) undo --install and remove the background service
cinder --version
```

## Privacy

Cinder connects to nothing on its own. Two buttons make a connection, and only when you click them:

- **Start** on the Network page runs the speed test against Cloudflare's server (`speed.cloudflare.com`), which
  sees your public IP address like any website does.
- **Check for updates** in Settings asks GitHub (`api.github.com`) for the newest release. GitHub sees your public
  IP address; nothing else about your PC is sent.

Anything else that goes to GitHub (a new release's download page, **Open GitHub issue**) opens in your web
browser, where you can see it.

**Create test report** saves a zip to your Desktop with this PC's hardware, readings and Cinder's logs. **Report a
bug** saves the same zip with your description of what went wrong. Your user and computer names, home folder, and
email and MAC addresses are removed, and sending the zip is up to you. **Copy system info** puts the System page on
the clipboard, cleaned the same way. **Open GitHub issue** fills in an issue in your browser for you to check before
you submit it.

Settings are kept in `~/.config/cinder` (Linux) or `%APPDATA%\Cinder` (Windows). Cinder also keeps a log and crash
reports on the PC, cleaned the same way; Settings has a button that opens the folder.

## Building

Needs Rust 1.88 or newer.

```bash
cargo build --release
cargo test
```

Linux builds need only a C toolchain (`build-essential`): graphics and windowing libraries are loaded at run time.
Packages: `packaging/package-linux.sh` and `packaging/windows/package.ps1` (needs Inno Setup 6 or newer).
CI builds and tests both platforms on every push to `main` and every pull request, and a `v*` tag makes a draft release.

## How it's put together

- `src/sys/linux.rs` and `src/sys/windows.rs`: everything platform-specific (sensors, graphics cards, processes,
  notifications, login items, single instance).
- `src/sampler.rs`: the sample format, alerts, recording, and the background thread that feeds the UI.
- `src/nvml.rs`: NVIDIA's monitoring library (NVML), loaded at run time, so Cinder builds and runs without CUDA or an
  NVIDIA card.
- `src/igcl.rs`: Intel's graphics driver library on Windows, loaded at run time. After editing its structs, check
  them with `tools/check_igcl_layout.c`.
- `src/sys/adlx.rs`: AMD graphics card tuning on Windows through AMD's ADLX library, loaded at run time. After
  editing its function tables, run `python3 tools/check_adlx_vtables.py <ADLX SDK>/SDK/Include`.
- `src/nvtask.rs`: NVIDIA tuning's background task on Windows.
- `src/tune.rs`: graphics card and processor tuning shared by the app and the background service.
- `src/helper.rs`: the Linux background service (`cinder.service`, runs as root) that applies tunes and drives
  fans. The app installs it through pkexec and checks the installed copy's checksum. The service takes its settings
  from one file only, which must belong to the user and not be writable by anyone else.
- `src/overlay.rs`, `src/hud.rs` and `src/fps.rs`: the game overlay's layout and MangoHud files, the overlay
  window on Windows, and its frame counter (Windows' event trace).
- `src/format.rs`: drives and formatting. `src/display.rs` and `src/edid.rs`: monitors and the data read from them.
  `src/smbios.rs`: memory modules.
- `src/net.rs`: the Network page's speed test (the system's curl, six connections each way, against Cloudflare),
  the adapter list and the update check.
- `src/diag.rs`: logs, crash reports, safe mode, the self-test, test reports and bug reports.
- `src/theme.rs`: the light and dark palettes, type sizes and fonts.

## License

MIT. The bundled Geist font is under the SIL Open Font License (`assets/fonts/Geist-LICENSE.txt`).

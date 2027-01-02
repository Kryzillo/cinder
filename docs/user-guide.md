# Cinder user guide

Every page and feature in detail. For a short introduction with pictures, see the [README](../README.md).

- [What works where](#what-works-where)
- [Features](#features)
- [Installing and removing](#installing-and-removing)
- [Updating](#updating)
- [Command line](#command-line)

## What works where

| | Linux | Windows 10 and 11 |
|---|---|---|
| Graphics card readings (AMD, NVIDIA, Intel) | Yes | Yes |
| Processor usage and clocks (AMD, Intel) | Yes | Yes |
| Processor temperature and power | Yes (power needs the [background service](#tuning) on most PCs) | Run on one Intel laptop and one AMD Ryzen 5 5600 desktop; others not yet. Needs the [PawnIO driver and Cinder's hardware service](#hardware-sensors-on-windows); without them, no |
| Motherboard sensors and case-fan speeds | Yes, where Linux has a driver for the board's chip; read on one real board (Nuvoton NCT6798D) | Experimental, off by default, read on one real board so far (ITE IT8688E): fan speeds, temperatures and voltages on 13 Nuvoton and ITE chips, with PawnIO and the hardware service |
| Memory, drives, network, displays, processes | Yes | Yes |
| Game overlay | Yes, drawn by [MangoHud](https://github.com/flightlessmango/MangoHud) | Yes, in Cinder's own window above the game |
| Tuning AMD Radeon graphics cards | Yes | Beta, off by default |
| Tuning NVIDIA graphics cards | Beta, off by default | Beta, off by default |
| Tuning Intel graphics cards | No | No |
| Tuning the processor | Yes | Boost and maximum clock only, through the power plan |
| Thermal throttling history | Yes, where the hardware reports it (see [Thermal history](#thermal-history)) | Graphics cards through their drivers; for the processor a firmware thermal zone that is limiting, and on Intel the processor's own reasons once the hardware service reads them (run on one laptop) |
| Processor and graphics stress tests | Yes | Yes. Cinder can stop a processor test for heat only where it reads the processor's temperature (the hardware service) |
| Variable refresh rate diagnostics | Yes; the setting itself only on KDE Plasma | NVIDIA and AMD through their drivers; Intel from the monitor's data only |
| Controlling case fans | Yes, on boards with a Nuvoton fan chip (`nct6775`) | Beta, off by default, not yet run on a real board: 8 Nuvoton chips, with PawnIO and the hardware service, while Cinder is open |
| Crashes and errors from the system's logs | Yes, with systemd's journal and an account that may read it. Run on one PC, whose log held program crashes only | Yes. Run on one laptop, whose logs held program crashes and speed limits only |
| Battery diagnostics | Simulated only: no Linux laptop has run it | Run on one laptop, plugged in; charging and running from the battery not yet |
| Performance over time, per game | With frame rates once they are set up. No real game has had enough sessions yet | With frame rates. Made-up sessions only |
| Network diagnostics | Yes, run on one wired PC; traffic per program for your own programs' TCP only | Yes, run on one wired laptop; traffic per program needs the one-time FPS permission |
| Drive health | Yes, through the system's UDisks2 service; without it, temperature and its limits only | Run on one laptop's NVMe drive (its health log and temperature, without the page) and on a VM's SATA drive. Real SATA, USB and spinning drives not yet tested |
| Memory errors | Only with error-correcting (ECC) memory; not yet tested on a PC that has it | Tested on a VM only, with no errors to count: only with ECC memory, and only errors the memory corrected |
| Drive benchmark | Yes, on a temporary file | Run on a VM and, without the page, on one laptop's NVMe drive |
| Drive activity history | Yes; per program for your own programs only | Tested on a VM only; per program it counts all reading and writing, not only drives |
| Game library | Steam, Heroic (two Epic games) and Sober on one real PC; Legendary not yet tested on a real install | Tested on a VM only, with made-up Steam and Epic Games installs; the rebuilt Epic Games launcher's games were read on one real PC with one game; one Xbox app game (Roblox) and Arena were played on one real PC; GOG Galaxy and Roblox from its own installer not yet tested |
| Game sessions | Yes, with frame rates after a one-time setup (games started by Steam only); two real Steam games had them, and a game from Heroic was recorded without | Two real games on one laptop (one from Steam, one from the rebuilt Epic Games launcher with anti-cheat): sessions with frame rates, after the one-time FPS permission; otherwise a VM with a stand-in for a game |

**Beta** and **experimental** parts stay off until you turn them on in **Settings → Experimental Features**. AMD tuning on
Windows has worked on one tester's card, and another tester reports that tuning works with an NVIDIA card. The motherboard's sensor chip has been read on one
real board on Windows; case fan control there has not run on real hardware yet. **Written, not yet run on real hardware** means the code is there and is checked against
simulated hardware only. Testers are wanted; [docs/windows-driver/testing.md](windows-driver/testing.md) says what
to check. No real hardware error has been seen by the new parts on either system, and a blue
screen and a pulled cable only in a Windows virtual machine. **Tested on a VM only** means it has run on Windows and worked, but only in a virtual machine with one
virtual SATA disk and no graphics card, without administrator rights: never on a real Windows PC, a real drive or a
real game. None of the last six rows needs root or administrator rights, except frame rates in game sessions on
Windows: those need the one-time FPS permission, which Windows asks an administrator to approve. On Linux, those rows
have run on one PC with three NVMe drives; parts of them have not run on the real thing yet, among them memory error
counts (the test PC has no ECC memory) and Legendary installs: [SUPPORT_MATRIX.md](../SUPPORT_MATRIX.md) says what ran where.

## Features

Cinder is organized as pages in a sidebar. Each heading below is one page, followed by the features that work
across pages. Readings your PC doesn't report are left out or shown as a dash.

### Overview

Everything important on one page:

- **Processor**: temperature, usage, power and clock, with the busiest thread, the fastest core and a load bar for
  every thread (grouped into P-cores and E-cores on processors that have both).
- **Graphics card**: temperature (hotspot where the card has one), usage, power, core and VRAM clocks in MHz, VRAM
  (the card's own memory) used and core voltage. Power is shown against the card's power cap on Linux, and on NVIDIA
  cards on Windows.
- A label names what is holding the graphics card back (power, current, voltage or temperature) on NVIDIA, Intel and
  AMD graphics. On Linux, AMD graphics cards older than RX 5000 don't report it. RX 5000 and RX 6000 cards should,
  but that hasn't been tried yet.
- **Temperatures**, **Memory** (RAM and swap), **Power** (total, split into processor and graphics card), **Cooling**,
  **Disk** (each drive's temperature and read and write speed) and **Network** (link speed, download and upload).
  Cooling shows the graphics card's fan and the motherboard's case fans (on Linux where the board's sensor chip has a
  driver; a second chip's fans are on the Sensors page only). A case fan that has stopped reads 0 RPM; a header where
  nothing has turned since Cinder started is left out, unless the background service runs it.
- Highest and average values since Cinder started, with a **Reset peaks** button. Choosing another graphics card
  starts its values afresh.
- A temperature turns red and explains itself when the graphics card (where its driver says why it is limited) or, on
  Linux, the processor is slowing down to cool off. A drive turns red when it reaches its own warning temperature; it
  may be slowing down then, but Cinder can't tell. On a PC that doesn't report processor throttling, a processor at
  its limit turns red too but only says it is at its limit.
- On Linux, a laptop's graphics card that has gone to sleep is left asleep: Cinder doesn't wake it to read it or to
  check its tune. Applying a tune wakes it once. Reading an idle graphics card once a second can keep it from going
  to sleep in the first place. On Windows, Cinder keeps reading a laptop's separate graphics card, which may keep it
  from powering down, and never shows it as asleep.

### Performance

- Graphs of power, temperature, usage, clocks, memory, disk and network over the last 1, 5, 15 or 60 minutes, plus a
  graph for every fan.
- Hover a graph to read every line's value at that moment.
- Up to one hour of history is kept while Cinder is open.

### Processes

- Every program with its processor share, memory, graphics card use and VRAM. On Linux, graphics card use and VRAM
  are shown only for programs running under your own account, and only where the driver reports them for each program.
  AMD's and Intel's (i915 and xe) do, except on some Intel chips and older kernels; NVIDIA's and nouveau don't, and
  the page then says so instead of showing 0%.
- Sort by any column and search by name or process number.
- End a program running under your own account. On Linux it is asked to quit, not forced. On Windows it is asked to
  close; a program without a window can't be asked, so it is ended at once.

### Sensors

- **Linux**: every sensor the system has, grouped by chip: temperatures, fans, voltages, currents and power from the
  processor, graphics card, motherboard, NVMe drives, Wi-Fi, battery and more.
- **Windows**: the processor's usage and clock, memory, and the graphics card's readings. With the
  [hardware service](#hardware-sensors-on-windows) also the processor's temperature and power and, if you switch it
  on, the motherboard sensor chip's fan speeds, temperatures and voltages. What this PC is without is listed under the
  sensors, with the reason.
- Each sensor shows the lowest and highest value Cinder has read. On Linux the sensors are read less often while this
  page is closed (every 30th reading, every 60th with the window hidden), so a short peak can be missed. Search by
  sensor or chip name.
- **Motherboard**: temperatures, measured voltages, fans and pumps, each with what it measures where something says so.
  Inputs nobody can name are in a fold of their own, because they may not be connected to anything. Point at a
  voltage or an unidentified input to see what is known about it. "No reading" stands for the values an unconnected
  input gives.
- **Voltages**: the sensor chip measures at its own pins. A few supplies are the same on every board with the chip and
  have a name (standby and the clock battery, on Nuvoton also +3.3V). For +12V, +5V, memory and most others the board
  decides which pin and which divider, so they are named only on the boards in Cinder's list
  ([SUPPORT_MATRIX.md](../SUPPORT_MATRIX.md) has it). The list comes from public lists and was not checked against a
  meter. On other boards they read "Voltage N", at the chip's pin.
- **Fan names**: click the pencil on a fan's or pump's row and type a name, such as "AIO pump". It is used on every
  page and survives a restart; leave it empty for the default name. Overlay lines keep the name they were added with:
  add such a line again to change it.
- On Linux a chip needs its driver loaded: Cinder's setup loads the one for Nuvoton NCT67xx chips; ITE, NCT668x and
  ASUS embedded controller chips need `it87`, `nct6683` or `asus-ec-sensors` from you.

### Hardware sensors on Windows

Windows gives the processor's temperature and power, and the case fans' speeds, only to a kernel driver. Cinder can
read them through one if you want it to. **They have run on two real PCs so far**, an Intel laptop and a Ryzen
desktop; the other processors and motherboard chips are checked against simulated hardware only.

- Two things are needed, both optional: **PawnIO**, a signed driver from [pawnio.eu](https://pawnio.eu/), and Cinder's
  **hardware service**. Cinder's setup program installs both, with one Windows permission prompt, unless you untick
  **Show processor temperature and power**. Or install PawnIO yourself and set up the service later in **Settings → Hardware
  sensors**. Without them Cinder works as
  before and says what is missing.
- The service runs with system rights only while Cinder is open. It sets case fan speeds only after you turn **Case fan
  control** on, never a power limit or voltage, and takes no commands from other programs. Cinder switches no Windows protection off and needs none off.
- Intel: the processor's and each core's temperature, power, the processor's power limits, what is holding the
  processor back, and the voltage each core requests. AMD (Ryzen and its relatives): the processor's temperature and
  power.
- The motherboard's sensor chip (fan speeds, temperatures, voltages; 13 Nuvoton and ITE chips) is a separate switch,
  off at first, under **Settings → Experimental Features**. So is [case fan control](#tuning).
- [docs/windows-driver/install.md](windows-driver/install.md) says how to set it up, update it and remove it,
  [support.md](windows-driver/support.md) what is read on which processor and chip, and
  [limits.md](windows-driver/limits.md) what is known not to work, with the open security concerns.

### Thermal history

- A record of every time the processor or graphics card itself reported being held back: by temperature, or by a
  power, current, voltage or other limit. It is kept across restarts in Cinder's settings folder, and Cinder never
  sends it anywhere.
- Cinder never calls a part throttled because it is hot: only what the hardware or its driver reports counts. A
  part that reports nothing says **Not reported** and why, never "not throttling".
- Each event: start, duration, the reasons given, what was running (a game from the library, a game Steam started
  on Linux, the full-screen program on Windows, or one of Cinder's stress tests or drive benchmarks), highest
  temperature, hotspot and memory temperature, clocks, power and
  load, and a graph of temperature and clock around it. These are measured; **Performance lost** is an estimate
  and is labeled as one.
- What each part reports right now, throttled time per day for the last 30 days (the breaks within an event don't
  count), and filters by part, by temperature limits or all limits, and by date.
- Reported on Linux by Intel processors, AMD graphics cards (RX 5000 and newer; so far only tried on an RX 7900 XTX),
  AMD processors with built-in graphics, Intel graphics and NVIDIA's driver; on Windows by NVIDIA's, AMD's and Intel's
  graphics drivers, and for the processor a firmware thermal zone that is limiting (mostly laptops), named as the
  zone's. On Intel processors the [hardware service](#hardware-sensors-on-windows) adds the processor's own reasons
  (run on one laptop). AMD desktop processors don't report it.

### Games

**Library**: the games installed on this PC, in one place.

- Point at a game for its last session's average FPS, 1% low, and average GPU and CPU usage and temperature, and
  a **Play** button (also on the game's own page). Play asks the game's launcher to start it; GOG games on Windows,
  Roblox's own app and games you added yourself are started directly.
- Read from the launchers' own files on this PC: Steam on Linux and Windows (every library folder, on every
  drive), Epic Games (the launcher as it has been for years, and the rebuilt one that installs per user), GOG
  Galaxy, the Xbox app, Roblox (also with Bloxstrap and its relatives) and the Battlestate Games launcher (Escape from
  Tarkov, Arena) on Windows; Heroic, Legendary and Sober (Roblox) on Linux; and the Minecraft launcher's Java Edition on
  both. Tools, add-ons and other software are left out, and an install two launchers know is listed once. The same game installed twice,
  in two folders, stays two entries, each labeled with its launcher and drive.
- A tile for each game, with its cover where the launcher keeps one on the PC (Steam, Heroic, Xbox games with a PNG
  logo, and the rebuilt Epic Games launcher) and its name where not. An Epic Games cover that isn't on the PC is
  downloaded from Epic's server when Cinder next starts, never on a rescan, and kept in
  `%LOCALAPPDATA%\Cinder\covers`; **Settings → Updates → Download Epic Games covers** switches that off (see
  [Privacy](privacy.md)). Search, sort, and filter by launcher or drive. Time played and last played come
  from the sessions Cinder recorded.
- **Add game** for a game no launcher lists: type its folder or program file, or pick a program that is running,
  and add it as a new game or as part of one in the library. An AppImage, or a program in a folder many programs
  share, counts on its own; otherwise every program in the game's folder counts as the game. Rename or hide any
  game; remove one you added. Nothing on disk is touched.
- The list follows what you install and remove within about a minute, and games on a drive you connect later (Xbox
  app games on such a drive need **Rescan**). **Rescan** looks at once.
- Not read: Heroic, Legendary, the EA app, Ubisoft Connect, Battle.net, Rockstar Games, Riot, Amazon Games and itch
  on Windows; Lutris, Bottles, itch, and Amazon games or games added by hand in Heroic on Linux. Add those games
  yourself.

**Sessions**: how the PC did each time you played.

- While Cinder is open, a session opens once a library game has run for 15 seconds and closes 15 seconds after it
  has gone; its times and figures run from when the game was first seen to when it was last seen. A game played
  with Cinder closed leaves no session; a hidden game gets none.
- Each session keeps its start, end and length; the lowest, average and highest of the graphics card's usage,
  clocks, temperatures, power, fan and VRAM, of the processor's usage, clock, temperature and power, and of RAM
  (the page shows the averages and peaks, and graphs of usage, temperature, power, clock and memory); every
  thread's average usage; how long each part was held back and why, with its events in the
  thermal history a click away; and what it ran on: hardware, drivers, system, tune and processor profile, the
  screens' modes, and the drive the game is on with what was read from and written to it, by any program, from about
  20 seconds into the session. A game on a filesystem spread over several drives shows its drive as "Not known",
  without drive figures.
- On a PC with more than one graphics card, a session is of the card shown when it opened. While another one is
  picked in Settings, its graphics readings have a gap.
- **Frame rates**: average FPS, 1% low, 0.1% low and frame-time percentiles, counted from about 20 seconds into the
  session. Where there are none, a session says "FPS not recorded" and why. Nothing missing is ever shown as 0.
  - On Windows they come from Windows' own record of every frame. Windows asks for permission once, when you turn on
    **Frame rates** on the Sessions tab, and they count at once. The overlay's FPS uses the same permission.
  - On Linux, click **Set up FPS** on the Sessions tab once and restart the PC. Games started by Steam are counted by
    Steam's own overlay, which has to be on for the game; Valve doesn't document that log, so a Steam update could end
    it. Games from other launchers (Heroic, Sober, the Minecraft launcher, Lutris, Bottles) and from Steam's Flatpak and Snap aren't counted: that
    would take a program loaded into the game, which Cinder doesn't do. Your desktop has to pass on
    `~/.config/environment.d`, as KDE Plasma does.
  - The setup is one file, `~/.config/environment.d/60-cinder-fps.conf`. Switching off **Settings → Frame rates in game
    sessions**, or uninstalling Cinder, removes it. While it's set up, Steam's log is written to memory (`/tmp`) whether
    or not Cinder runs, up to about 40 MB for an hour at 144 FPS; Cinder clears it while it runs.
- Open a game for its total time played and its sessions. A session opens under its own row, with its figures and
  graphs, and can be put side by side with another. The Sessions tab lists every session, sorted by newest, longest, game or highest FPS.
- A game still running when Cinder closes is kept up to that moment and marked cut short; if Cinder crashes or is
  killed, the last minute at most is lost. The last 500 sessions are kept, and you can delete one, one game's or all of them.

### System

- What is in the PC: processor, graphics card (driver, VRAM, PCI IDs, other cards installed), motherboard and BIOS,
  memory, storage, operating system and displays. For the motherboard also its sensor chip, what Cinder reads from it,
  whether that was tested with a real board, and where the sensor names come from.
- **Memory modules** one by one: maker and part number, slot, size, type, rank and speed, with a flag on a module
  running below its rated speed (XMP or EXPO not turned on). Windows also shows the voltage each
  module is set to.
- Linux adds more: the P-core and E-core split, maximum boost clock, thermal throttle count (Intel processors, the only
  ones that count it), the graphics card's PCIe link (while the card is awake) and VBIOS, memory temperature and the
  desktop environment.
- **Copy system info** and **Create test report** for bug reports (see [Privacy](privacy.md)).

### Display

- For each monitor, what it can do, read from the monitor itself: maker, model, size, native resolution, refresh
  range, variable refresh (FreeSync and HDMI VRR), HDR formats and brightness, color depth, and its fastest HDMI
  link and HDMI features.
- What the connection is doing now: the port, and the resolution and refresh rate in use (on Linux these two need a
  Wayland session). Windows adds whether HDR is on, bits per color and color format; KDE Plasma on Wayland adds
  scale, HDR and the variable refresh setting.
- **Variable refresh rate** for each monitor, as three separate answers: supported (by the graphics card, the monitor
  and the connection), switched on, and in use now. "In use now" only ever comes from a state Cinder observed: on
  Linux the desktop's request to the driver, counted only when the driver and the mode in use don't rule it out;
  NVIDIA's driver on Windows. AMD's Windows driver reports supported and switched on but not active, and Cinder says
  it can't verify the rest. With it: the range, the refresh rate now, low framerate compensation, the frame rate
  against the range (during a game session that records frame rates; on Windows also with the overlay showing FPS or
  frame times), and the reason when variable refresh isn't in use. It names
  FreeSync, G-SYNC, G-SYNC Compatible, HDMI VRR and DisplayPort Adaptive-Sync.
- This page only reads. It changes no display settings, and never shows, saves or reports a monitor's serial number.

### Drives

Three tabs: Drives, Activity and Benchmark.

- Each drive's model, size, kind (NVMe, SATA SSD, hard drive, USB, SD card), temperature, read and write speed, and
  the PCIe link of NVMe drives. Hard drives aren't asked for a temperature, so they can stay spun down.
- Partitions with space used (drive letters on Windows), and how many Steam games are on each drive.
- **Format a spare drive.** On Linux Cinder erases the drive and makes one exFAT or ext4 partition through the
  system's disk service; on Windows it opens Windows' own Format window. Drives the system is using can't be chosen,
  the dialog lists everything that would be lost, and on Linux you have to type ERASE. There, Cinder stays open until
  the format is done.
- A drive plugged in or pulled out while Cinder runs is found again within about half a minute.

**Activity**: what each drive read and wrote, and how quickly it answered.

- Read and write speed, operations per second and response time, for one drive or all together, over the last
  hour, 24 hours, 7 days, 30 days or dates you type. What a drive doesn't report says "Not reported", never zero.
- **Totals** for each drive: read, written, fastest read and write, response time, time busy and how many
  operations were waiting on average.
- **Slow response periods**: when a busy drive's average response time stayed above a line for its kind for 30
  seconds or more; a long range lists the newest 200. This is Cinder's own rule of thumb, and the page says so: not a
  standard, not a fault report.
- **Programs**: which programs are reading and writing now, and the three busiest of each busy minute in a saved
  range. Linux counts bytes that reached a drive, for your own programs only; Windows counts everything a program
  reads and writes (files, network and devices). Neither says which drive a program used.
- The last hour is kept in memory, so after a restart it only has what Cinder has read since: it is then headed
  "Since Cinder started…", and earlier readings are under the longer ranges. While Cinder is open, those are kept
  minute by minute and written every five minutes and when Cinder closes, for 30 days, 90 days (the default) or a
  year; Settings → History and recording switches it off. Old months are deleted whole, when Cinder starts, so up to a
  month more than you chose can still be there. If Cinder wasn't used for some months, or the PC's clock was wrong,
  older months stay until enough newer ones have been recorded. Cinder never sends any of it anywhere.

**Benchmark**: how fast a drive reads and writes.

- Reads and writes in order (large blocks) and at random places (small blocks), each with one request at a time
  and with several. Results: MB/s, requests a second, average request time and its percentiles.
- Cinder writes one temporary file on the filesystem you pick, never the bare drive, and removes it when the
  benchmark ends, when you stop it and when Cinder closes. Nothing else on the drive is touched.
- **Start…** shows the free space needed, the most the run will write and how long it takes; nothing runs until
  you confirm. It refuses when the file doesn't fit beside the space it keeps clear, and each write test stops at
  a limit, to spare the drive.
- The tests go past the system's cache and are checked against the drive's own counters. A figure memory helped
  with is marked **Cached**, one that couldn't be checked **Not verified**, and notes say when heat, other
  programs, a nearly full filesystem, encryption or a USB enclosure shaped the result.
- Past runs are kept (the last 100) to open and to compare, up to four at a time; the comparison says what
  differs between their set-ups. Figures in doubt (cached, not verified, a busy or overheated drive) are marked there
  and in the list of past runs too.
- Network folders and filesystems in memory aren't offered; read-only ones, and FUSE ones on Linux, are listed with
  the reason they can't be used. No root or administrator rights: where
  you may not create files, Cinder says so and stops there.

### Health

Three parts, and a fourth on a PC with a battery: Drives and memory, Crashes and errors, Performance, and Battery.
**Refresh** reads them again. None of them needs root or administrator rights.

**Drives and memory**

- A card for every drive with the drive's own verdict (Good, Attention, Critical, or Unknown when it couldn't be
  read), lifetime used, temperature and its most serious warning. A Critical drive, or memory errors that couldn't
  be corrected, are also said at the top; those and anything at Attention are marked beside Health in the sidebar.
- A drive's details: every warning with what to do about it, spare storage against the drive's own limit, lifetime
  used over time, an estimate of the
  rated life left (labeled as an estimate, and only once there is enough to judge from), temperature with its
  limits and a graph over the last hour to 30 days, power-on time, unsafe shutdowns, total read and written,
  error counts, an NVMe drive's warning flags and a SATA drive's SMART attributes.
- **Memory**: corrected and uncorrected error counts where the PC has error-correcting (ECC) memory. Without it
  the page says the memory isn't error-correcting, never that it has no errors. Windows only counts errors the
  memory corrected.
- What isn't reported says "Not reported"; a drive that gives nothing says why (not available, needs more rights,
  couldn't be read); an old reading is marked stale, and a temperature from the last health read, not a live
  sensor, is marked "when read".
- Cinder only reads what the drives report: every 10 minutes, on **Refresh**, and when a drive is plugged in or pulled
  out. It never starts a self-test and needs no root or administrator rights. It is built not to wake a sleeping hard
  drive: on Linux it reads what UDisks2 already holds, and on Windows it goes by Windows' own word on whether the
  drive is awake, which hasn't been tried on a real drive yet. No serial number is shown or saved.
- It can notify you when a drive turns critical or the memory reports new errors.
- Linux reads through the system's UDisks2 service (NVMe needs UDisks2 2.10 or newer) and the kernel's EDAC
  counters; Windows asks the drives and its event log. On Windows a SATA drive with no temperature from Windows
  shows the one in its own SMART attributes, as it was at the last health read.

**Crashes and errors**: what the system's own logs say went wrong.

- Blue screens and kernel panics, unexpected shutdowns, errors the hardware reported (processor, memory, PCIe),
  graphics driver errors, drive and file system errors, kernel errors, speed limits set by the firmware, and programs
  that crashed. The newest is first; the same thing within a day is one event with a count.
- Each event has a category (CPU, GPU, RAM, Storage, Motherboard, PCIe, Drivers, Operating system or Unknown), a
  severity (Critical, Medium or Low), how sure the category is, and why. **A category is where to look first, not the
  cause.** A crashed program is Low and Unknown unless the log says more.
- Click an event for its details and **What Cinder recorded before this**: temperatures, power, use, clocks and memory
  in the ten minutes before, whether a part was held back, and whether a game or one of Cinder's own tests was
  running. It needs the sensor log (below) and Cinder to have been open. A sudden stop can take the last minute or two
  with it.
- Health is marked in the sidebar for a critical hardware event of the last 24 hours, until you open this part.
- Search the list, or filter it by category, severity and time. A log Cinder can't read is named with the reason,
  never taken for "no problems".
- **Clear history** empties Cinder's list. The system's logs stay as they are, and what they already hold isn't listed
  again.
- **Save diagnostic report** saves a zip for whoever helps you: see [Privacy](privacy.md) for what it holds and leaves
  out.
- The logs are read when Cinder starts (30 days back the first time), every 10 minutes and on Refresh. Linux needs
  systemd's journal and an account that may read it (in the group `systemd-journal`, `adm` or `wheel`); otherwise the
  page says "Needs more rights" and lists only your own programs' crashes. On Windows, crash dump files need an
  administrator, so Cinder doesn't open them.
- **The sensor log** keeps the main readings once a minute for 7 days: temperatures, power, use, clocks and memory.
  It holds no names of games or programs. Its switch is **Settings → History and recording → Sensor log**, on to begin
  with. Off keeps nothing new, and what is there goes after a week.

**Performance**: does a game run worse than it did on this PC? (The graphs of the last hour are the page called
Performance in the sidebar.)

- For each game, the newest 3 [sessions](#games) against up to 10 before them. Only sessions that can be compared
  count: 10 minutes or longer, with the same processor, graphics card, screen mode, tune and power source. It takes 6
  of them before Cinder says anything.
- Compared: average FPS, 1% and 0.1% lows, clocks, use, power, temperatures, fans, time held back by heat or
  a power limit, how long the game's drive takes to answer, and memory. Without frame rates a slower
  game shows only in clocks, temperatures and power.
- A change counts when all 3 newest sessions are past your threshold and it is bigger than the earlier sessions differ
  among themselves. **What counts as a change** sets the thresholds: 10% performance and 8 °C to begin with.
- A finding shows before and now, how sure it is, what changed along with it (graphics driver, BIOS, system, heat,
  power, fans, drive, memory) and what to try. It never says that a part is failing or that something is the cause.
- Cinder can't read a game's own settings. After you change its resolution, quality or frame limit, click **I changed
  this game's settings**, and its comparison starts over. **Compare with older sessions again** takes that back.
- **Drive response times**: the last 7 days against the time before, up to 60 days back, from the saved drive activity.
- It isn't a sure test: a drop near the threshold is often missed when a game's sessions differ much, and a slow
  decline over months can stay under it at every step.

**Battery** (only on a PC with a battery; a UPS and the batteries of mice, controllers and headsets are left out)

- Reported by the battery: maker, model, design and full-charge capacity, capacity left, charge, voltage, status,
  charge or discharge rate and time left. Temperature and charge cycles only where the battery gives them.
- Calculated by Cinder: wear, which is how much less a full charge holds than when the battery was new, and the full
  charge compared with new. What the battery leaves out and Cinder works out instead is there too, apart from what it
  reports.
- Graphs of the charge over 24 hours or 7 days, and of full-charge capacity and wear by day; charges a week (after 7
  days), time on battery and full charges used. All of it only for the time Cinder was open.
- Cinder only reads the battery: no charge limit, no calibration, no alert about wear.

### Network

- The connection in use: adapter, Wi-Fi or Ethernet, link speed, addresses, router, data received and sent, and Wi-Fi
  signal.
- A list of all adapters when there is more than one, and a live graph of download and upload across all of them.
- A **speed test** against Cloudflare for download, upload, ping and jitter. It runs only when you click Start, and
  uses up to about 800 MB of data on a gigabit line.
- **Connection details**: adapter, status, driver (Linux), link speed, traffic now, IP addresses, router and DNS
  servers, and for Wi-Fi the name, band and signal (on Windows these three need Windows' location access). The hardware
  (MAC) address and the Wi-Fi name stay hidden until you click **Show**. Link speed is what the adapter agreed on with
  your router or switch, not your internet speed.
- **Latency**: switch on **Monitor latency** to time how long up to 4 targets take to answer, every 1, 2, 5 or 10
  seconds while Cinder is open. Your router is there from the start; add 1.1.1.1, 8.8.8.8 or **Other…** (a name or an
  address, with `:443` or another port to time a TCP connection instead of a ping). For each: average, lowest,
  highest, jitter, loss and interruptions, live or over the last 24 hours or 7 days. If only the far targets are slow,
  the trouble is past your router; if the router is slow too, look at the cable or the Wi-Fi first.
- A target that never answered says "Doesn't answer" and has no loss figure: many routers and servers never answer.
  Sleep and time without a network don't count as loss.
- **Errors and events**: an adapter's bytes, packets, errors and drops; TCP connections reset and packets sent again,
  for the whole PC; and disconnections, reconnections, changes of link speed and targets that stopped answering.
- **Programs using the network**: each program's download, upload, total and connections, read only while the list is
  on the screen. On Windows what a program moves needs the overlay's one-time FPS permission; without it only
  connections are shown. Linux shows your own programs' TCP traffic only, so not UDP, which most online games and voice
  chats use.
- **Network notifications**, off to begin with and only while latency is monitored: lost answers (10%), slow answers
  (150 ms), a disconnection, an adapter that is gone and a changed link speed, at most once every 15 minutes each.

### Game overlay

Design an overlay with a live preview of your screen, then show it over your games.

- **Lines**: graphics card, processor, VRAM, RAM, FPS, frame-time graph, load per processor thread, resolution,
  graphics card name and time of day. Each line can be switched on or off and moved up or down.
- **Extra readings** on a line: graphics card temperatures, fan, clock, power and voltage; processor clock; VRAM
  clock; swap; frame time.
- **Ready-made layouts**: FPS, Basic, Detailed and Everything turn the lines and their readings on and off. Position,
  size, colors and the order of the lines stay. Everything has a line for each processor thread, so with many threads it
  can be taller than a small screen: the preview shows it, and **Load per CPU thread** turns those lines off.
- **Profiles**: **Save as profile** keeps the layout in the editor under a name. Click a profile to load it, then
  **Apply**; its × deletes it. Saving under the same name replaces the profile.
- **Any sensor** from the Sensors page as its own line, with your own label.
- **Layout and look**: eight positions plus a pixel offset, vertical or horizontal, readings per line, text size,
  background opacity, rounded corners, text outline and eight colors.

**On Linux** the overlay is drawn by MangoHud, which has to be installed; Cinder writes MangoHud's settings files
for you.

- In Steam's Game Mode (Steam Deck, SteamOS), **Game Mode only** sets which of the four levels of Steam's Performance
  Overlay shows your layout. It has no effect on the desktop.
- On a normal desktop, click **Copy** beside **Desktop mode** and paste it into the game's Launch Options in Steam:
  `PRESSURE_VESSEL_FILESYSTEMS_RO=/run/cinder mangohud %command%`. The first part lets the game's container read
  Cinder's readings; with `mangohud %command%` alone, processor power shows a hyphen, and so does total
  power with a separate graphics card.
- A MangoHud config you already had is set aside as `MangoHud.conf.bak-<number>` (or `presets.conf.bak-<number>`) in
  the same folder, not overwritten. **Remove**, and uninstalling Cinder, delete Cinder's files and put the newest copy
  that was set aside back; without one, Steam's own layouts come back.
- Linux also has lines for processor power, total power, and the graphics API and Proton versions, and extra
  readings for processor temperature and the game's memory. Processor power needs the background service. Total power
  is left out in games with NVIDIA and Intel graphics cards, whose drivers have no power reading MangoHud can use.

**On Windows** Cinder draws the overlay in its own window on top of the game and puts nothing inside the game.

- **Alt+Shift+F9** hides and shows it (**Settings → Keybinds** changes the keys). Cinder has to stay open (it can be minimized), and the overlay updates once a
  second.
- It works over borderless and windowed games. A game in exclusive fullscreen hides it, because Windows then shows
  nothing but the game; the page names a game that did this. Choose Borderless or Fullscreen windowed in that game.
- FPS is counted for the game in front: Direct3D 9 to 12, Vulkan and OpenGL games, including Microsoft Store games.
  Windows asks for permission once, when you turn on **Frame rates** on the page, and it counts at once. It lets
  programs on your Windows account read when other programs draw frames and how much they send over the network.

### Tuning

All changes are a draft until you click **Apply**.

**Background service** (Linux)

- Set up from inside the app with one password prompt; it needs systemd. It applies your tune at every boot, runs
  the fan curves and reads processor power. If your home folder is encrypted and only unlocks when you log in, the
  tune is applied shortly after that.
- Every 10 seconds it checks that your AMD graphics card and processor settings are still in place, and applies
  them again if they changed (after sleep, for example). It leaves a sleeping graphics card asleep, and doesn't touch
  the graphics card or the processor when your tune has no settings for them.
- For AMD graphics cards, setup also adds a kernel boot option that unlocks tuning, and the PC has to be restarted
  once. Where Cinder can't add it (Arch, for example), the Tuning page says how to add it by hand.

**Graphics card**

| | Linux | Windows |
|---|---|---|
| **AMD Radeon** | Power limit, maximum core and VRAM clock, voltage offset, power profile, fan curve, Zero RPM and minimum fan speed | Beta, RX 5000 and newer, through AMD's driver: power limit, maximum and minimum core clock, VRAM clock, voltage, fan curve and Zero RPM |
| **NVIDIA** (beta) | Power limit, core and VRAM clock offsets, fan curve | The same, through a background task set up with one permission prompt |
| **Intel** | Not tunable | Not tunable |

- The page shows what your card and its driver offer. On Linux, RX 400/500 and Vega 56/64 cards get no clock controls;
  the fan curve and the minimum fan speed need an RX 7000 or newer, and Zero RPM also Linux 6.13 or newer. Graphics
  built into a processor (Ryzen laptops, Steam Deck) aren't tuned there.
- An AMD tune belongs to the card it was made for. If you change the card, Cinder applies none of its graphics card
  settings until you choose to use them on the new card or to start from stock. Processor and case fan settings are
  still applied. (A tune saved by pre-release 1 or older names no card until you apply it again.)
- Save graphics card settings as named **presets**. Loading a preset or **Stock** (the manufacturer's settings)
  fills the editor; click Apply to put it on the card. In a PC with a Radeon and an NVIDIA card, both only change the
  card Cinder is showing.
- Every graphics card value is kept inside the range the card itself reports.
- If the PC crashes or loses power after a change, the graphics card's clocks and voltage stay at stock afterwards
  until you apply the tune again. Power limits, fans and processor settings are still applied.
- An NVIDIA fan curve goes to full speed at 90 °C or if the temperature can't be read, and gives the fans back to
  the card if the driver reports an error.
- On Windows there is no service. An AMD tune is applied when Cinder starts, so turn on Open at login to keep it. Each
  time Cinder applies one, also when it starts, everything set on AMD Software's Tuning page is reset first. An NVIDIA
  tune is applied at sign-in and after sleep by its background task.

**Processor**

- Live readings: boost state, the clock held under heavy load, temperature against the processor's own limit, power
  against its limits, what is holding it back, and every thread's kind (P-core or E-core), usage, clock,
  temperature and core voltage. Core voltage and the limit reasons need an Intel Core processor (Sandy Bridge or newer) and the background
  service on Linux. On Windows the temperature, power, voltage and limit reasons need the
  [hardware service](#hardware-sensors-on-windows); the tab says what is missing and why. The core voltage is the one
  each core requests from its regulator, not a measured one.
- Linux: power limits (sustained and boost) on Intel processors, with Stock, Balanced and Eco presets worked out
  from the processor's rated power; Turbo Boost or Core boost on or off, a maximum clock (separate for P-cores and
  E-cores) and the energy preference, on Intel and AMD processors. AMD processors' power limits are the
  firmware's, and the tab says so.
- Windows: boost on or off and a maximum clock (separate for P-cores and E-cores), set on the active power plan
  for plugged in and battery, without administrator rights. Cinder notes the plan's own values first and puts them back
  when a setting returns to Stock or Cinder is uninstalled. Game Mode and other Windows power profiles can
  override the plan. After switching plans, click **Apply again**: the button appears under **Limits side by side**
  while your saved settings aren't in force. With the hardware service on an Intel processor, the tab also shows the
  power limits the processor holds. Cinder doesn't change them on Windows: set them in the BIOS.
- **Limits side by side**: in force now, saved, the firmware's own, and what Cinder can set. After Apply, every
  setting is read back and anything the firmware locked or ignored is named.
- Save processor settings as named **profiles**. **Before and after** compares the minute before an applied change with
  the minute after; **Profiles compared** lists each profile's newest full-load stress test with score per watt,
  comparing only tests of the same length.

**Case fans** (Linux: boards with a Nuvoton `nct6775` fan chip; Windows, beta: the differences are below)

- Each fan header the motherboard can control can follow the motherboard, run at a fixed speed, or follow a curve on
  the processor's temperature, the graphics card's, or whichever is hotter. On some older boards a header only shows
  its speed. Headers can be renamed.
- Fans you control go to full speed if the processor or graphics card reaches 90 °C, or if a temperature their
  curve follows can't be read. They go back to the motherboard's control when you pick **Motherboard** again and when
  the background service stops. One that had a fixed speed before Cinder (set in the BIOS or by another program) goes to
  full speed instead, until the PC restarts. If the fan driver refuses to take a fan back, that fan runs at full speed
  until the PC restarts too, and the page says so.
- **On Windows** this is in beta, off until you turn on **Case fan control** in Settings → Experimental Features, and
  has not run on a real board yet. It needs PawnIO, the hardware service and one of 8 Nuvoton chips. What differs:
  - Fans follow your settings only while Cinder is open, minimized included. Within about 20 seconds of closing it they
    are back on the motherboard's control.
  - Never use it on a pump, and leave it off on a PC you depend on.
  - The slowest speed is 20%. A fan that stands still for 10 seconds goes back to the motherboard.
  - A fan that isn't turning, or that the BIOS runs at a fixed speed, is left alone.
  - Of the graphics cards only an NVIDIA card's temperature can be followed.
  - After the PC or the service crashed, or a power cut, the fans stay with the motherboard until you click Apply again
    (switching NVIDIA tuning on or off counts as that too).
  - While another monitoring or fan program keeps Cinder from the sensor chip, the fans keep their last speed, even when
    the PC gets hot. Close such programs.

### Stress test

- A test never starts by itself: **Start…** shows a warning first, and nothing runs until you confirm it. **What this
  test does, and what it can't**, below the button, explains it.
- **Processor**: all cores or a single core, running sums with known answers; a wrong answer fails the test. A
  steady full load, not a torture test (no AVX2 or AVX-512, almost no memory use): passing doesn't prove an
  overclock or undervolt is stable.
- **Graphics**: four levels from a gentle warm-up to full load, drawn in a second window (OpenGL on Linux,
  Direct3D 12 on Windows). A crash or hang of that window, a lost graphics device and, where the system reports
  it, a driver reset end the test and are reported. It doesn't detect wrong pixels or test video memory. It doesn't
  start on a PC with two graphics cards that Cinder can't tell apart, since it might watch the wrong one's temperature.
- On Windows, Cinder keeps the PC from going to sleep by itself during a test. On Linux, turn automatic sleep off
  before a long one: a test ends when the PC goes to sleep.
- 1 to 60 minutes. Cinder stops the test at temperatures you set, when a temperature it is watching disappears,
  when readings stop, when the load fails, when you press Stop and when Cinder closes. Where it can't read a
  temperature (the processor on Windows without the hardware service) it says before you start that it can't stop
  the test for heat.
- While it runs: temperature, clock, power, score, fans, graphs, every thread's clock, and whether the part is being
  held back and by what, or that this PC can't tell. The last 50 results are kept; a results file that can't be read
  is set aside, not written over.

### Alerts and recordings

- **Alerts**: a desktop notification when the graphics card or the processor passes a temperature you set (the
  processor on Windows only with the [hardware service](#hardware-sensors-on-windows)), and on Linux when your tune
  had changed and Cinder applied it again.
- **Recordings**: click **Record** (Ctrl+R, unless you changed it) to save the main readings (processor, graphics card, memory, drives,
  network, power and fans) to a CSV file in `Documents/Cinder`. The other sensors on the Sensors page aren't in it.

### Settings, updates and keybinds

- Light, dark or the system's appearance; Celsius or Fahrenheit; readings every 0.5, 1 or 2 seconds; open at login.
- **History and recording**: how long drive activity is kept (off, 30 days, 90 days or a year), and switches for
  the names of the programs using the drives, game sessions, their frame rates, the sensor log and health
  alerts. All are on to begin with, and Cinder never sends what they keep anywhere.
- Choose which graphics card to show on a PC with more than one.
- **Updates**: Cinder asks GitHub when it starts, and every 12 hours while it's open, whether a newer stable version is out (or a
  pre-release, with **Download pre-release versions** on), and shows a notice if there is one (**Settings → Updates** has
  both switches). **Check for updates** there looks again. Nothing is
  downloaded until you click **Download and install**, and nothing changes until you then click **Restart and
  update**. See [Updating](#updating).
- **Download Epic Games covers** (Windows, on the same card): whether Cinder fetches the covers of your installed
  Epic Games games that aren't on the PC, once each time it starts. On to begin with.
- **Report a bug**, **Create test report** and **Open GitHub issue**: see [Privacy](privacy.md).
- **Safe mode** is for when Cinder won't start or draws wrongly: it draws without the graphics card and doesn't
  load the graphics drivers' libraries or the system's fonts. On Windows, graphics card tuning and some readings are
  then missing; on Linux, only the readings and tuning controls of NVIDIA cards are. Names in scripts such as Chinese
  or Arabic show as boxes. Cinder switches to it by itself if it crashed while starting, and stays in it until you
  click **Try normal mode**.
- **Keybinds**: every one can be changed, removed or reset on its own. Click it, then press the new keys; keys that
  another keybind has move over to this one, and Cinder says which one lost them. It comes with Ctrl+1 to Ctrl+9 for
  Overview, Performance, Processes, Sensors, Network, Thermal history, System, Display and Drives, Ctrl+Comma for
  Settings, Ctrl+R to record, Ctrl+Plus, Ctrl+Minus and Ctrl+0 to zoom, Ctrl+Q to quit and, on Windows, Alt+Shift+F9
  to hide and show the game overlay. Games, Health, Tuning, Stress test and Game overlay have none until you give them
  one. (On Linux MangoHud draws the overlay and has keys of its own.)
- Starting Cinder twice brings the open window to the front.

## Installing and removing

The files are under [Download](../README.md#download).

- **Linux** needs glibc 2.34 or newer. That means Ubuntu 22.04, Debian 12, Fedora 35, RHEL 9 or SteamOS 3.5, or any
  later version of those. The speed test and updates use the system's `curl`, and alerts use `notify-send`;
  without them those features say so and do nothing.
- **Windows** needs Windows 10 version 1809 or newer. The installer needs no administrator rights. It isn't
  code-signed yet, so Windows may warn about an unknown publisher ([Code signing policy](../README.md#code-signing-policy)).
- **To remove Cinder**: your settings are left in place.
  - On Linux use Uninstall in Settings (or `~/.local/share/cinder/cinder --uninstall`), which also removes the background service and the
    boot option it added.
  - A Linux copy you never installed has no Uninstall button. Quit Cinder and run `./cinder --uninstall` in its folder,
    which removes the background service and the boot option if you set them up. Then delete the folder.
  - On Windows use Uninstall in Cinder's Settings (since Beta 0.21.1) or Windows' Settings → Apps. That also deletes the covers Cinder downloaded, and puts back the processor settings and an AMD graphics card that Cinder
    tuned. If you set up NVIDIA tuning, Windows asks for permission to remove its background task: say yes, or the task
    stays on the PC. The same goes for the hardware service, with a prompt of its own. Then it asks
    whether to remove PawnIO too: keep it if another monitoring or fan control program uses it.
  - The Windows portable copy: if you tuned the graphics card or the processor, click **Stock settings**, then
    **Apply** on that tab first, and turn off NVIDIA tuning and Open at login. If you set up the hardware service,
    click **Remove** on the Hardware sensors card in Settings. Then quit Cinder and delete its folder.
  - The Windows setup program has two extras: **Show frame rates (FPS) in games** and **Show processor
    temperature and power**, which installs PawnIO. Both are ticked at first: untick what you don't want. Windows asks for
    permission once for both. You can turn both on or off later in Cinder.
    Updates from inside Cinder never ask about them.
  - On Windows, uninstalling also takes back the permission to count frames, with a prompt of its own. For the portable
    copy, run `cinder.exe --fps-undo` in its folder before you delete it.
  - If you used **Allow FPS…** in Beta 0.21.5 or older, your account stays in Windows' Performance Log Users group. To leave it, run
    `net localgroup "Performance Log Users" <account> /delete` as administrator (the group's name is translated on
    Windows in other languages).

## Updating

Beta 0.19.2 and older can't update themselves: quit Cinder first (Ctrl+Q), then install the new version over it once.
(The Windows setup program closes Cinder by itself.) From Beta 0.20.0 and its pre-releases on, when a newer version is
out, **Settings → Updates** shows both version numbers and what's new.

1. **Download and install** fetches the file made for your system from Cinder's
   [releases](https://github.com/Kryzillo/cinder/releases) and checks its size, its SHA-256 checksum and the release's
   signature before anything else happens to it.
2. **Restart and update** closes Cinder, puts the new version in place and opens it again. No password is needed for
   that. Settings, history and "Open at login" stay as they are.

How it's put in place depends on how you installed Cinder: on Windows its own setup program runs (with a progress
window and no questions), on Linux the new version's own installer, and a portable copy is swapped where it is (with
an installed copy on the same Linux account, that one is updated and opened). If any of that fails, the version you
had stays, and Cinder says why. Only finished releases are offered, unless you turn on **Download pre-release versions**
(since Beta 0.21.2); drafts never are. Where Cinder can't
update itself (built from source, or in a folder it may not change), it says so and links to the release.

Since Beta 0.21.3 Cinder also checks that the release's checksum list is signed with Cinder's own key, which isn't kept on
GitHub: somebody who took over the GitHub account couldn't make Cinder install a file of theirs. That protects updates,
not a first download from the releases page; [release-signing.md](release-signing.md) says how to check one by
hand. On Linux, a version with a changed background service asks for **Set up…** once more. Until then the
service that is running keeps your tune and fans going.

## Command line

```
cinder                 open the app
cinder --safe-mode     start in safe mode (see Settings, updates and keybinds)
cinder --self-test     find the hardware, take a few readings and check them; prints PASS or FAIL (exit code 0 or 1)
cinder --install       (Linux) add to the app menu and start at login
cinder --uninstall     (Linux) undo --install and remove the background service
cinder --version
```

On Windows, Command Prompt doesn't wait for Cinder: use `start /b /wait cinder --self-test` to get the output and the
exit code. The result is also saved in `%LOCALAPPDATA%\Cinder\logs\self-test.txt`. The self-test checks the graphics
card picked in Settings.

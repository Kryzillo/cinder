# Changelog

Version numbers: before 1.0.0 the releases are called **Beta 0.N.P**, where N is the number of the beta release and P
counts changes made between releases. The betas before 0.19.0 were numbered 3.0.0-beta.N.

## Beta 0.22.0

Released 2027-01-01.

- The Windows setup program has two extras: **Show frame rates (FPS) in games** and **Show processor temperature and
  power**, which installs the PawnIO driver and Cinder's hardware service. Both are ticked at first, and Windows asks for
  permission once. Both can still be turned on and off in Cinder.
- Settings has **Remove PawnIO…** once Cinder's hardware service is removed. It opens Windows' list of apps.
- Uninstalling Cinder on Windows asks whether to remove PawnIO too.
- Cinder looks for updates every 12 hours while it's open, not only when it starts. "Later" puts off that version only.
- Frame rates on Windows are one switch on the Sessions tab and the Game overlay page. Windows asks for permission once and
  they count at once: no more signing out. Cinder now lets your account read only the records it needs, instead of adding
  it to a Windows group, and uninstalling takes that back. The Network page's traffic for each program uses the same
  permission.
- NVIDIA cards whose driver gives no power the usual way (RTX 4060 for one) are asked for the driver's two other power
  readings. Where there is none at all, the Overview says "Not reported", and the test report says what the driver
  answered.
- Windows: a thermal zone that gives a reason to limit while every zone's limit is at 100% no longer counts as limiting the
  processor. Some desktop boards do that all day, which filled the thermal history.
- The message about an NVIDIA tune that couldn't be applied says where NVIDIA tuning is turned on.
- Settings starts with Hardware sensors (PawnIO) and Experimental Features.
- Saved overlay profiles are bigger buttons.
- Crashes and errors (Linux): a graphics card that was reset and came back is one entry, with the program it was working
  for and what the card complained about. Before, the first failed step was listed as "couldn't bring the card back".
- PCIe errors and program crashes in the seconds after a graphics card's reset are said to come from it, instead of
  being listed as serious hardware errors. Entries an older version saved are put right.
- A PC that was reset or lost power is listed as that again on systems that keep few old logs, like SteamOS.
- The last full minute before a crash is no longer lost from the sensor log: each minute is written to the drive at once.
- cinder.log says which tune was saved, when clocks are held at stock after a crash or a reset, when a run ended without closing,
  and which serious errors the system logged.

## Beta 0.21.5

Released 2027-01-01.

- The Game overlay page has four **ready-made layouts**: FPS, Basic, Detailed and Everything. They turn the lines and
  their readings on and off and keep your position, size and colors. On Linux, the old Level 1 to 4 buttons only chose
  where Steam's Game Mode shows your layout and did nothing on the desktop; that choice is now a menu marked **Game Mode
  only**.
- **Save as profile** on the Game overlay page keeps a layout under a name, to load again later.
- Tuning: the processor's sliders are on the left, like the graphics card's. On Windows, turning a clock limit on or off
  no longer moves its switch.
- Games: pointing at a game shows its figures and **Play** twice as fast, and the movement is smoother.
- Linux: in games started by Steam on the normal desktop, the overlay's **processor power** showed a hyphen, and so did
  **total power** with a separate graphics card, because Steam's container hid Cinder's readings from the game. The launch
  option on the Game overlay page now shares them. **Copy it again** for games you set up before.

## Beta 0.21.4

Released 2026-12-31.

- Pointing at a game in the library shows its **last session** (average FPS, 1% low, and the average GPU and CPU usage and
  temperature) over a blurred copy of its cover, with a green **Play** button. Play asks the game's launcher to start it. GOG
  games on Windows, Roblox's own app and games you added yourself are started directly. For Minecraft: Java Edition,
  Escape from Tarkov and Arena it opens their launcher.
- A game's own page has its **cover** and a **Play** button, beside its time played, sessions and last time played.
- A session **opens right under its row**, on a game's page and in the Sessions tab, instead of below the whole list.
- The library is sorted by **last played** unless you pick another order. Games never played here come last, by name.
- Clicking the page you're on in the sidebar takes you **back to its start**: out of a game, a drive or another tab, and up
  to the top.
- The **version** is shown beside Cinder's name at the top left.
- The game library finds **Roblox**: its own app on Windows (also from the Microsoft Store, and with Bloxstrap, Fishstrap,
  Froststrap or Voidstrap in their usual folders), and **Sober** on Linux. Playing it is recorded as a session. On Windows,
  Roblox waiting in the background without a window doesn't count, and Roblox Studio isn't the game. Sober's sessions have
  no frame rates.
- The game library finds **Minecraft: Java Edition** from the Minecraft launcher, on Windows and on Linux (also the
  launcher's Flatpak). The launcher alone doesn't count as playing. The game is known by the launcher's own
  Java: set to use another one, it isn't noticed, and a mod installer or (on Linux) a server run with it counts too. On
  Linux it has no frame rates.
- Windows: the library finds **Escape from Tarkov** and **Arena** installed with the Battlestate Games launcher, with the
  launcher's own drawings as covers.
- Windows: the Minecraft launcher from the Xbox app is no longer listed as a game, and the small program that starts an
  Xbox app game no longer keeps its session open.
- The library's square and wide pictures are made into upright covers: a logo's color fills the tile, an icon without a
  background gets a dark shade of its own color, and anything else a blurred copy of itself behind it.
- Windows: a game whose anti-cheat keeps other programs from looking into it could be missed by sessions. When
  Windows refuses Cinder's usual question about a program, it now asks only where the program's file is.
- A session's program is no longer named after a crash reporter that started before the game.

## Beta 0.21.3

Released 2026-12-31.

- Linux: game sessions keep **frame rates**: average FPS, 1% and 0.1% lows and frame-time graphs, for games started by
  Steam (not its Flatpak or Snap). Click **Set up FPS** on the Games page's Sessions tab once, then restart the PC.
  They count in performance over time and on the Display page too. Games from other launchers aren't counted, because
  that would take a program loaded into the game.
- Linux: Epic games installed with Heroic show their **covers**; GOG games do where Heroic saved a picture.
- Updates are **signed**: before it installs one, Cinder checks that the release's checksum list was signed with Cinder's
  own key, which isn't kept on GitHub. A release without that signature is shown but not installed. Beta 0.21.2 and older
  don't check it yet, so this protects every update after this one.
- Windows: the setup program's details show its version.

## Beta 0.21.2

Released 2026-12-30.

**Added**

- Windows: **case fan control**, in beta and off by default. Fixed speeds and curves in Tuning → Case fans, on boards
  with one of 8 Nuvoton chips, with PawnIO and the hardware service. It has not run on a real board yet. The fans follow your
  settings while Cinder is open and go back to the motherboard when it closes. Turn it on in Settings → Experimental
  Features.
- Settings → Updates: **pre-releases** can be offered too, so testing one no longer means installing by hand.
- Tuning → Graphics says how to turn GPU tuning on while it's off, with a button that opens that setting.
- Windows: the Overlay page says so when a game's fullscreen mode is hiding the overlay.

**Changed**

- Settings: everything still being tested is in one box, **Experimental Features**: AMD tuning (Windows), NVIDIA tuning,
  motherboard sensors and case fan control. AMD and NVIDIA tuning are now called beta, and each is there only on a PC
  with such a card.
- Windows: the uninstaller is called `uninstall.exe` instead of `unins000.exe`.
- Windows: if you use the hardware service, click **Update…** in Settings → Hardware sensors after updating.

**Known limits**

- Windows: while another monitoring or fan program keeps Cinder from the sensor chip, case fans it runs keep their last
  speed, even when the PC gets hot.
- Windows: a Direct3D 11 game in exclusive fullscreen hides the overlay. Use the game's borderless mode.

## Beta 0.21.1

Released 2026-12-29.

- Windows: Settings → Troubleshooting has **Uninstall…** too, as on Linux. It says what goes and what stays, then starts
  the same uninstaller as Windows' Settings → Apps. In the portable copy, the row says how to remove it and opens its
  folder.

## Beta 0.21.0

Released 2026-12-29, after two pre-releases (`0.21.0-pre.1` and `0.21.0-pre.2`). This entry is what changed since the
second one; coming from Beta 0.20.0, the two entries below are new too.

Five new parts: named motherboard readings, a list of crashes and errors, battery diagnostics, performance over time
for each game, and network diagnostics. Each has run in part on one Linux PC and one Windows laptop, and much of it
only with made-up readings; [SUPPORT_MATRIX.md](SUPPORT_MATRIX.md) says exactly what ran where. None of it needs root
or administrator rights, except what each program moves over the network on Windows: that needs the same one-time
permission as the FPS counter.

- Linux: the background service didn't change since pre-release 1. Coming from Beta 0.20.0, click **Set up…** once.
- Windows: if you use the hardware service, click **Update…** in Settings → Hardware sensors to get the motherboard's
  voltages. Until then the older service keeps giving what it gave before.

**Motherboard sensors and fan names** (Sensors)

- The motherboard's card has parts: Temperatures, "Voltages · measured", Fans and pumps, and a closed fold,
  "Unidentified inputs: may not be connected to anything". Point at a voltage or an unidentified temperature to see
  what is known about it.
- Voltages the sensor chip wires inside itself have names on the common Nuvoton and ITE chips (standby and the clock
  battery, on Nuvoton also +3.3V). +12V, +5V, memory and the like are named only on boards in Cinder's list, which
  comes from public lists and wasn't checked against a meter. On any other board they read "Voltage N", as measured
  at the chip's pin, and say so.
- What an unconnected input gives (0 °C and less, 125 °C and more, 0 V) shows as "No reading".
- Any fan or pump input can be renamed with the pencil on its row, on Linux and Windows. The name is kept and used on
  every page, and for overlay lines added from then on. Until now only Tuning on Linux could do that.
- System → Motherboard: the sensor chip, what Cinder reads from it, whether that was tested with a real board, and
  where the names come from.
- Linux: ITE, Nuvoton NCT668x and ASUS embedded controller chips count as the motherboard's. Their fans can be
  renamed, and those of ITE and NCT668x chips now reach Overview. Fan speeds are still only set on NCT67xx chips, and the page says so.
- Windows: the hardware service also reads the sensor chip's voltages. The motherboard switch stays experimental and
  off by default, and still no chip has been read on a real board there.
- The memory's "Voltage" is now "Configured voltage": it is what the memory is set to, not a measurement.

**Crashes and errors** (Health, new)

- What the system's own logs hold: blue screens and kernel panics, unexpected shutdowns, errors the hardware reported
  (processor, memory, PCIe), graphics driver errors, drive and file system errors, kernel errors, speed limits set by
  the firmware, and programs that crashed (on Windows also ones that stopped responding).
- Each has a category, a severity, how sure the category is, and why. A category is not a cause, and the page says so.
- An event opens to its details and to what Cinder recorded in the ten minutes before it: temperatures, power, use,
  clocks, memory, throttling, a running game or one of Cinder's own tests.
- Search, and filters by category, severity and time. The same thing within a day is one event with a count.
- A log Cinder can't read is named with the reason, never shown as "no problems".
- **Clear history** empties Cinder's list only, never the system's logs.
- Health is marked in the sidebar for a critical hardware event of the last 24 hours, until you open this part.

**Sensor log** (Settings → History and recording, new, on by default)

- One line of the main readings a minute, kept for 7 days on this PC, so that a crash can be shown with what came
  before it. It holds no names of games or programs. The switch stops it.

**Diagnostic report**

- **Save diagnostic report** on that page saves the same zip as **Create test report** in Settings. It now starts with
  a summary and adds the crashes and errors, driver versions, a line for each battery, the network adapters with
  their error counts, and the last 3 days of the sensor log.
- It also removes more: IP addresses, serial numbers, unique ids, Windows account numbers, Wi-Fi names, host names and
  the folders of other accounts. It never names a program that crashed, nor a server you monitor.

**Battery** (Health, new, only on PCs with a battery)

- What the battery reports (maker, model, design and full-charge capacity, energy left, voltage, status, rate, time
  left, and temperature and charge cycles where it gives them), and apart from it what Cinder works out: wear, and
  the full charge compared with new.
- Graphs of the charge (24 hours, 7 days) and of full-charge capacity and wear by day, how often it is charged in a
  week, and time on battery. All of it only for the time Cinder was open.
- Cinder only reads: it sets no charge limit and gives no alert about wear.

**Performance over time** (Health → Performance, new)

- Compares a game's newest 3 sessions with up to 10 before them, on the same hardware, tune, screen mode and power
  source: does it run slower, do parts run hotter, do fans turn faster, does the game's drive answer slower?
- A finding shows before and now, how sure it is, what changed along with it (a driver, the BIOS, the system, heat,
  power…) and what to try. It never says that a part is failing or what the cause is.
- It takes 6 comparable sessions of 10 minutes or more. Sessions from older versions of Cinder have no readings under
  load. On Windows desktops their frame rates still count; on laptops, which didn't record the power source, and on
  Linux, 6 new sessions are needed.
- Linux has no frame rates, so there it compares clocks, temperatures, power, fans and throttling.
- **I changed this game's settings** starts a game's comparison over; Cinder can't read a game's own settings.
- Drive response times: the last 7 days against the weeks before.
- It misses things: a 12% drop is often missed when a game's sessions differ by 3% among themselves.

**Network diagnostics** (Network)

- **Connection details**: adapter, link speed, traffic, addresses, router, DNS servers, and for Wi-Fi the name, band
  and signal (on Windows too). The hardware address and the Wi-Fi name stay hidden until you click **Show**.
- **Latency**, off until you switch it on: how long up to 4 targets take to answer, with loss, jitter and
  interruptions, live and over 24 hours or 7 days. The router is in the list from the start; no other target is
  contacted unless you add it.
- **Errors and events**: an adapter's errors and drops, TCP connections reset and packets sent again, disconnections
  and changes of link speed.
- **Programs using the network**: what each program moves, read only while the list is on the screen. Linux shows your
  own programs' TCP traffic only.
- Notifications about lost or slow answers, a disconnection or a changed link speed, off by default.

**Layout**

- The switches between a page's parts (Games, Drives, Health, Tuning, Stress test, Thermal history) are large buttons
  with an icon and a name.
- Tuning uses the whole width of the window, in up to three columns. On Linux the tune guard is at the top, and the
  processor's threads are in up to four tables side by side.
- Stress test: one large **Start…** button, and what the test does and can't do is in a fold. The warning before
  every start is unchanged. While a test runs, **Stop** is as large.
- Dates are written month first (Dec 29, 2026).
- If the settings file is damaged and Cinder starts over, the sensor log stays off until you turn it on again.

## Beta 0.21.0 pre-release 2

A pre-release (`0.21.0-pre.2`). Cinder's updater never offers pre-releases, so this one has to be downloaded by hand.

**Epic Games on Windows: the rebuilt launcher, and covers**

- Games installed with the rebuilt Epic Games launcher (the one that installs under your own account) are now in the
  library, so they get a tile and can get game sessions like any other game in it. That launcher no longer writes
  the files Cinder read, so until now none of its games were found. The launcher as it was before is still read, and a
  game both know is listed once, under the same id as before, so its sessions stay with it.
  Run on one real PC with one game installed in the rebuilt launcher: the game was listed, with the launcher's own
  cover. What the launcher's list looks like after a game is removed or moved hasn't been seen.
- Epic Games games now have covers. A cover the rebuilt launcher keeps on the PC is read from there. Any other is
  downloaded from Epic's server (`epicgames.com`) once each time Cinder starts, after the library is read: never on
  a rescan, at most 60 per start, and kept in `%LOCALAPPDATA%\Cinder\covers`, which uninstalling Cinder deletes.
  The tiles show them as they arrive, without a restart.
- **This is a second thing Cinder connects to by itself**, next to the update check. Epic's server sees your public
  IP address, which covers are asked for, and that the program asking is Cinder. **Settings → Updates → Download
  Epic Games covers** switches it off; it is on to begin with, also for settings saved by an older version. Off,
  covers already downloaded still show and the other games show their names. Cinder only asks `https` addresses on
  `epicgames.com`, follows no redirect, and keeps only what is a picture. The README's Privacy section has the
  details.
- Not yet run on a real PC: the download itself. In Cinder it was tested against a stand-in for Epic's server only;
  asked by hand with the same curl options, Epic's server did answer with one game's cover, with no redirect. For the
  launcher as it was before, the addresses of the covers come from a catalog file whose format is taken from other
  projects' descriptions and hasn't been checked against a real file: if it differs, those games keep showing their
  names.
- Tested for the first time with real games, on one laptop: the overlay's FPS and the sessions' frame rates in a
  Steam game and in a game from the rebuilt Epic Games launcher that runs with anti-cheat. FPS shows a dash until
  **Allow FPS…** on the Game overlay page was used and Windows was signed in again.
- If the settings file is damaged and Cinder starts over, covers aren't downloaded until you turn the switch on
  again, like the update check.

## Beta 0.21.0 pre-release 1

A pre-release (`0.21.0-pre.1`). Cinder's updater never offers pre-releases, so this one has to be downloaded by hand.

One new thing: on Windows, Cinder can now read the processor's temperature and power, and the case fans' speeds.
Windows only gives those to a kernel driver, so this needs two things that are both optional and that Cinder never
installs by itself: **PawnIO**, a signed driver you install yourself from [pawnio.eu](https://pawnio.eu/), and a small
background service of Cinder's own, set up with one click and one permission prompt. Without them Cinder works as
before.

**It has run on one real Windows PC, an Intel laptop** (Core i7-12800HX): temperatures, power, the power limits
and "held back by heat" read there, and the power agreed with Windows' own meter. No AMD processor, no other Intel
model, no motherboard sensor chip and no fan has run it: for those, every reading is written from public
documentation and other programs' source and checked against simulated hardware only. Testers are wanted:
[docs/windows-driver/install.md](docs/windows-driver/install.md) says how to set it up and remove it,
[docs/windows-driver/testing.md](docs/windows-driver/testing.md) what to check, what to send back and what was run,
and [docs/windows-driver/limits.md](docs/windows-driver/limits.md) what is known not to work.

It also fixes problems found in the Linux code while the two systems were compared.

- Linux: the background service changed, so Cinder asks you to click Set up… (your password) once more. The service
  that is running keeps your tune and fans going until then.

**Hardware sensors on Windows** (Settings → Hardware sensors, new)

- The card says what PawnIO and Cinder's service are for, which state they are in, and offers the one thing that
  state allows: **Get PawnIO…** (opens its site), **Set up…**, **Update…** after a Cinder update, and **Remove**.
  Nothing is installed or set up until you click a button, and each of them goes through Windows' own permission
  prompt. Cinder's downloads aren't code-signed yet, so the prompt shows an unknown publisher.
- The service is a copy of Cinder in Program Files that Windows runs with system rights, because PawnIO admits nobody
  else. It runs only while Cinder is open: it starts when Cinder opens and stops about 15 seconds after the last
  Cinder window closed. It reads once a second and takes no commands from anyone. It sets no fan speed, power
  limit or voltage.
- Intel processors (Core and its relatives): the processor's temperature and each core's, the processor's own
  temperature limit, power, the processor's power limits (sustained, boost, time window, locked or not; shown,
  not changed; one that is switched off says so), what is holding the processor back, and the voltage each core
  requests. The last two in full only on the models Cinder knows them for (Skylake to Arrow Lake; the voltage also
  on Sandy Bridge to Broadwell).
- AMD processors (Ryzen, Threadripper, EPYC from the first Zen on): the processor's temperature and power, and on
  the models Cinder knows the dies of, the hottest die's temperature. The temperature limit shown is typical of the
  kind, and marked as an assumption. AMD gives no core voltage, power limits or limit reasons that Cinder could rely
  on, and the pages say so.
- Cinder needs PawnIO 2.2.0 or newer and says so when it finds an older one. It never downloads, installs, updates
  or removes PawnIO. No Windows protection (Secure Boot, Memory Integrity, driver signature enforcement) is switched
  off or has to be; where Windows won't load the driver, Cinder says so and reads nothing.
- PawnIO can't be updated or removed while Cinder's service has it open: close Cinder and wait a quarter of a
  minute first.
- Uninstalling Cinder asks Windows' permission to remove the service too. PawnIO stays: it is yours.

**Motherboard sensor chip on Windows** (experimental, off until you switch it on)

- A switch on the same card: fan speeds and the board's own temperatures from the motherboard's sensor chip, on 13
  chips (Nuvoton NCT6791D to NCT6799D, ITE IT8620E, IT8628E, IT8686E, IT8688E, IT8689E). Any other chip is named and
  left alone. Laptops usually have none of them.
- Experimental means: it has never read a real board. It sets no fan speed, but a chip like this can't be read
  without writing a few bytes to it first, and on Nuvoton chips Cinder opens the lock on the sensor registers when
  the firmware closed it; [docs/windows-driver/support.md](docs/windows-driver/support.md) lists every byte.
  Don't use it together with the board maker's own fan program.
- No voltages and no fan control on Windows. A board temperature is shown under the chip's own input name, never as
  the processor's.

**What the pages do with it**

- A reading this PC is without now says why, on both systems, and on Windows what to do about it: Overview, Sensors,
  Tuning → Processor, Stress test, the game overlay's page and the processor temperature alert. Until now Windows
  showed a dash or a fixed sentence.
- Windows, once the service reads: Sensors lists the processor's temperature and power and the motherboard chip's
  rows; total power is the processor's plus the graphics card's; a processor stress test can stop for heat; the
  processor temperature alert and the overlay's processor temperature and power lines work; game sessions record
  the processor's temperature and power.
- Windows: Tuning → Processor shows the processor's power limits. Cinder doesn't change them on Windows:
  set them in the BIOS.
- Windows, fixed: Cinder crashed at every start on a laptop with Intel graphics and an older Intel driver (inside
  Intel's Vulkan driver), and then ran in safe mode. It now draws with Direct3D 12 on Intel graphics.
- Windows: a firmware thermal zone that is limiting has a line of its own and is no longer worded as the
  processor's, once the service reads the processor's own reasons.
- Windows: the average clock is now the average of the cores' own clocks, as on Linux. This is the one figure
  that changes on Windows without the hardware service too.
- "Hottest core" is now the hottest core's own reading, on both systems; on AMD processors it is the hottest die's
  and is called that. A PC that only has the whole processor's temperature shows no hottest-core figure any more,
  where it used to show a copy of the processor's. A stress test stops on the hotter of the two, as before.
- Core voltage is called what it is everywhere: the voltage each core requests from its regulator, not a measured
  one.
- Test reports hold the hardware service's state, its status file and its log.

**Linux fixes**

- The background service's status file can now only be read by your own account and root. It carries the
  processor's power, which other accounts on the PC have no business reading. A second account on the same PC that
  runs Cinder no longer gets the service's power, core voltages and limit reasons.
- A case fan whose speed can't be set goes back to the motherboard's control (or to full speed) while Cinder keeps
  trying. Until now it stayed under Cinder's control at whatever speed it had.
- When a temperature that the case fans went by can no longer be read, every fan with a custom setting runs at full
  speed until it is back, fixed speeds included. A reading of 0 °C or less counts as no reading, for the case fans
  and for an NVIDIA fan curve.
- A boost power limit (PL2) below the sustained one (PL1) is refused by the background service too, not only by the
  page: neither limit is changed.
- No false power figure after sleep: the processor's power (and an Intel Arc card's) is worked out by a clock that
  keeps counting while the PC sleeps, and never across a sleep. A counter that can no longer be read gives no
  power, not the last figure.
- The processor's energy counter is picked by its name, not by the order of the system's folders, so app and
  background service always read the same one.

## Beta 0.20.0

Released 2026-12-28, after four pre-releases (`0.20.0-pre.1` to `0.20.0-pre.4`, 2026-12-25 to 2026-12-27). What changed
between those is at the end of this entry; coming from Beta 0.19.2, everything here is new.

Five new things: updates from inside Cinder, a thermal throttling history, a much fuller Processor tab, processor and
graphics stress tests, and variable refresh rate diagnostics. Most of it has only run on one Linux PC (Intel
processor, AMD graphics card) and a Windows virtual machine without a graphics card;
[SUPPORT_MATRIX.md](SUPPORT_MATRIX.md) says exactly what ran where.

Five more came after those: a Health page for drives and memory, a drive benchmark, a history of drive activity, a
game library, and a record of every game session. None of them needs root or administrator rights, except frame
rates in game sessions on Windows: those need the one-time FPS permission, which Windows asks an administrator to
approve. They have run end to end on the same Linux PC (three NVMe drives), though never in its window on the real
desktop, and on Windows in the same virtual machine (one virtual SATA disk, no NVMe drive, no graphics card), where
every new page was used without administrator rights. No real game has been played with either: a stand-in program took
its place.

- Linux: the background service changed, so Cinder asks you to click Set up… (your password) once more. On Intel PCs
  Setup now also loads the kernel's `msr` driver (and adds `/etc/modules-load.d/cinder-msr.conf`, which uninstalling
  removes). The service only reads three processor registers through it, for core voltage and limit reasons; it never
  writes one.

**Keybinds** (Settings → Keybinds, new since pre-release 4)

- Every keybind can be changed, removed or reset on its own: opening each page, recording, zooming, quitting and, on
  Windows, hiding and showing the game overlay. Click it, then press the new keys.
- Games, Health, Tuning, Stress test and Game overlay, which had no keys, can be given some.
- No two keybinds share keys: ones already in use move to the keybind you're changing, and Cinder says which one lost
  them. Keys that text fields need (copy, paste, undo), Alt+F4 and plain letters are refused.
- A keybind now takes exactly its keys: Ctrl+Shift+R no longer records. Holding Ctrl+R down no longer starts and stops a
  recording over and over.
- Windows: when another program already uses the overlay's keys, Cinder says so. Until now they just did nothing.

**Updates from inside Cinder**

- Cinder now asks GitHub once each time it starts whether a newer stable version is out. If so, a notice shows both
  version numbers; if not, or if the check fails, it says nothing. If GitHub can't be reached yet, it tries up to
  three more times in the next few minutes; after that it never checks again by itself while it's open, and **Settings
  → Updates → Check when Cinder starts** turns it off. (Until now Cinder made no connection by itself.)
- **Settings → Updates** shows the installed and the newest version, what's new, and buttons to check, download and
  install. Nothing is downloaded until you click **Download and install**, and nothing changes until you click
  **Restart and update**.
- Only finished releases are offered: never drafts, pre-releases, or versions tagged alpha, beta or rc.
- The download comes from Cinder's own releases on GitHub only, and its size and SHA-256 checksums are checked before
  it's used. A download that breaks off or doesn't match is thrown away.
- On Windows the update runs Cinder's setup program; on Linux the new version installs itself; a portable copy is
  swapped where it is. No password or administrator rights. If it fails, the version you had stays and Cinder says
  why.
- An update keeps "Open at login" as you set it. Linux: so does installing a new version by hand over an old one, which
  used to switch it back on.

**Thermal history** (new page)

- Records every time the processor or graphics card itself reports being held back: by temperature, or by a power,
  current, voltage or other limit. Each event has its start, how long it lasted, the reasons the hardware gave, what
  was running (a game from the library, a game Steam started on Linux, the full-screen program on Windows, or one
  of Cinder's stress tests or drive benchmarks), the highest
  temperature, hotspot and memory temperature, clocks, power and load. The history is kept across restarts.
- Cinder never decides a part is throttling because it is hot. Only what the processor, the graphics card or its
  driver reports counts, and a short blip has to last a few seconds before it becomes an event.
- A part that reports nothing is shown as **Not reported**, with the reason, never as "not throttling" and never as
  zero.
- Readings taken during an event are measured, and its averages cover only the seconds the part was held back.
  **Performance lost** is an estimate (the clock under load against the
  30 seconds before) and is labeled as one.
- The page shows what each part reports right now, throttled time per day for the last 30 days, and a list of events
  you can filter by part, by temperature limits or all limits, and by date. Open an event for its readings and a
  graph of temperature and clock around it. **Clear history** asks first.
- Where the reasons come from:
  - Linux: Intel processors' own thermal throttle counters; with the background service, Intel's power and current
    limit flags too; AMD graphics cards (RX 5000 and newer; so far only tried on an RX 7900 XTX) and AMD processors
    with built-in graphics, from the driver's metrics table; Intel graphics' throttle reasons; NVIDIA's driver.
  - Windows: NVIDIA's, AMD's and Intel's graphics drivers. Windows never passes on the processor's own
    throttling. Where the firmware has thermal zones (mostly laptops), Cinder records when one of them is limiting,
    worded "Limited by a thermal zone of this PC", since the zone may not be the processor's.
  - Not reported: AMD desktop processors on Linux, processors on Windows except while a thermal zone is limiting,
    and graphics cards on the open nouveau and radeon drivers.
- A saved history that can't be read, or has entries that can't, is kept as `thermal-history.bad.json` and the page
  says so; it is never written over. An event doesn't run on across the PC sleeping.
- Overview: the processor's temperature is only called thermal throttling when the processor reports it. On a PC
  that doesn't report it (a Ryzen desktop on Linux) a reading at the limit still turns red, but says "At its
  temperature limit" and that this PC doesn't report whether the processor is slowing down. A Ryzen's limit is
  Cinder's assumption and is shown as "about 95 °C (typical for this kind of processor)".
- Overview's "Limited by…" label now also appears for AMD cards on Windows and Intel cards on Linux, and can name a
  current or voltage limit.

**Tuning → Processor**

- Live readings above the controls: boost state with the base and top clock, the clock held under heavy load,
  temperature against the processor's own limit, power against its limits, and what is holding the processor back.
- A row for every thread: P-core or E-core, usage, clock, temperature and, on Intel under Linux with the background
  service, core voltage (Core processors from Sandy Bridge on).
- **Limits side by side**: what is in force now, what you saved, the firmware's own value and the range Cinder can set.
  Limits the firmware owns say so instead of offering a control that does nothing.
- Power-limit presets (Stock, Balanced, Eco) worked out from the processor's rated power, and your own **profiles**:
  save the processor settings under a name, load one into the editor, then Apply.
- After Apply, Cinder reads every setting back and says which ones the firmware locked or ignored.
- **Before and after**: the minute before a change against the minute after: temperature, top clock, power and usage.
  It starts once the change has been applied; a failed or canceled Apply shows none.
- **Profiles compared**: the newest full-load stress test of each profile, with score per watt and the difference
  from Stock, between tests of the same length only. **Benchmark this profile** runs a 60-second test, after the
  usual warning, with the Stress test page's safety limits.
- Windows: the Tuning page now always shows, with a Processor tab. Boost on or off and a maximum clock (separate for
  P-cores and E-cores) are set on the active power plan, for plugged in and battery, without administrator rights.
  Cinder notes the plan's own values first and puts them back when a setting returns to Stock, and when Cinder is
  uninstalled. Power limits, core voltage and limit reasons stay unavailable on Windows (they need a kernel driver),
  and the tab says so. Windows also marks P-cores and E-cores now.
- Fixed: the stock maximum clock no longer drops when boost is off.

**Stress test** (new page)

- A test never starts by itself. **Start…** opens a warning that says what will happen; nothing runs until you
  confirm it. One test at a time.
- Pick the load and a duration of 1, 5, 10, 30 or 60 minutes, and the temperatures at which Cinder stops the test.
  It also stops if a temperature it is watching disappears, if readings stop updating, if the load fails, if the
  graphics card reports a critical state, when you press Stop (on the page, in its header, or see the time left in
  the sidebar) and when Cinder closes.
- Where a temperature can't be read (the processor on Windows), the page and the warning say plainly that Cinder
  can't stop the test for heat.
- While a test runs: time left, temperature against its limit, clock, power, score, fans, live graphs, the clock of
  every thread, and whether the part is being held back and by what. Where the PC doesn't report throttling, it says
  it can't be told. The graphics test also shows the memory temperature where the card reports one, and a fan that
  only reports a percentage shows that.
- The last 50 results are saved and listed; click one to open it. Readings the PC didn't have say "not reported",
  and "Held back" names the reasons the PC could report ("None of: temperature, power limit"). A results file that
  can't be read is kept as `stress-results.bad.json` and the page says so.
- Time, score and averages count from when the load starts working. A test interrupted by the PC sleeping ends as
  stopped, not as a fault.
- **Processor test**: all cores or a single core (tied to the fastest core on Linux). It runs sums with known
  answers and reports a wrong answer as a failure. It is a steady full load, not a torture test: no AVX2 or
  AVX-512, and it barely touches memory. Passing doesn't prove an overclock or undervolt is stable.
- **Graphics test**: Cinder opens a second window that draws a demanding scene on the graphics card: Light, Medium,
  Heavy or Extreme. Closing that window ends the test as stopped by you, not as a failure. A crash or a hang of that window, a lost graphics device and
  a driver reset (where the system reports one: Linux 6.14 or newer, Windows' event log) end the test and are
  reported. It doesn't detect wrong pixels and doesn't test video memory. It refuses to run on a software renderer
  and in safe mode. OpenGL on Linux, Direct3D 12 on Windows.

**Display → Variable refresh rate**

- A card for each monitor that keeps three things apart: **Supported by** the graphics card, the monitor and the
  connection; **Switched on**; and **In use now**. "In use now" is only ever shown from a state Cinder observed,
  never from support or a setting alone. When it can't be verified, the card says so and why. On Linux that state
  is the desktop's request to the driver; it isn't counted when the driver says the output can't vary its rate or
  the mode in use is outside the monitor's range, and the card then says the desktop is asking but the driver can't.
- The range, the refresh rate now, low framerate compensation (supported by the range; "likely at work" is marked
  as an inference), and plain reasons when variable refresh isn't in use.
- Names FreeSync, G-SYNC, G-SYNC Compatible, HDMI VRR and DisplayPort Adaptive-Sync.
- Linux: reads the kernel's own variable refresh properties for each output, on any desktop. For this the Display
  page (and only that page) opens the graphics device read-only for a moment; it changes nothing, and a device no
  other program holds is left alone after the first look. KDE's setting (Never, Always,
  Automatic) is shown as before; other desktops' settings can't be read.
- Windows: NVIDIA's driver reports supported, requested and active (driver 525 or newer); AMD's driver reports
  supported and switched on, with no "active" state; Intel: what the monitor lists only. A driver that couldn't
  be asked gives "Can't be verified", never "Not supported". The frame rate is placed
  against the range while Cinder's frame counter runs: with the overlay showing FPS or frame times, or during a game
  session that records frame rates.
- Monitors: FreeSync ranges above 255 Hz, DisplayPort Adaptive-Sync ranges and continuous-frequency ranges are now
  read.

**Health** (new page)

- A card for every drive: the drive's own verdict (Good, Attention or Critical; Unknown when its verdict couldn't
  be read, never shown as good), lifetime used, temperature, and its most serious warning. A drive that is Critical,
  or memory errors that couldn't be corrected, are also said at the top of the page; those and anything at
  Attention are marked beside Health in the sidebar.
- Click a drive for its details: every warning in plain words with what to do about it, spare storage left against
  the drive's own limit, lifetime used over time,
  temperature with the drive's limits and the time it has spent above them, a temperature graph (last hour, 24
  hours, 7 days or 30 days), power-on time, power cycles, unsafe shutdowns, total read and written, media and data
  errors, error log entries, an NVMe drive's own warning flags and a SATA drive's SMART attributes as the drive
  gives them.
- **Estimated life left** is an estimate and says so: the drive's rated lifetime against how fast it has been
  written lately. It only appears once a drive has used 3% of its rated lifetime and Cinder has 14 days of its own
  readings.
- **Memory**: corrected and uncorrected error counts on PCs with error-correcting (ECC) memory, with the module
  where the system names it. Without ECC the page says "Not reported on this PC: its memory isn't
  error-correcting", never "no errors". Cinder never guesses at memory errors from anything else.
- What a drive doesn't report reads "Not reported", never zero. A drive that gives nothing says why: Not
  available, Needs more rights, or Couldn't be read. A reading more than 30 minutes old is marked stale. A
  temperature that comes from the drive's last health read, not from a live sensor, is marked "when read".
- Cinder only reads what the drives report: it never starts a self-test or changes a setting. It is built not to wake
  a sleeping hard drive: on Linux it reads what UDisks2 already holds; on Windows it goes by Windows' own word on
  whether the drive is awake, not yet tried on a real one. It reads every 10 minutes, when you press **Refresh** and
  when a drive is plugged in or pulled out, and keeps one reading per drive a day (two years at most) for the wear
  graph and for "5 more than on 13 Dec 2026".
- **Health alerts** (Settings, on by default): a notification when a drive turns critical or the memory reports
  new errors; errors the memory corrected itself notify at most once a day.
- Where it comes from:
  - Linux: the system's UDisks2 service (NVMe drives need UDisks2 2.10 or newer). Without UDisks2, only the
    temperature, its limits and the too-hot alarm from the kernel's own sensor. Memory errors from the kernel's
    EDAC counters.
  - Windows: an NVMe drive's health log, other drives' SMART verdict and attributes, asked for without administrator
    rights. A spinning hard drive is read only when Cinder starts, when it's plugged in and when you press Refresh,
    and only while it is awake. A SATA drive Windows has no temperature for, and a hard drive (which is never asked
    for one), show the temperature from the drive's own SMART attribute (194, else 190) as it was at the last health
    read, and a note says so. The limits a SATA drive sets for its attributes ("Fails at") are left out: Windows shows
    them only to administrators. Memory: corrected errors from Windows' event log; Windows stops the PC on an error it
    can't correct rather than counting it, and the page says so.
- No serial number is shown or saved. Cinder tells drives apart across restarts by a key made by scrambling the
  model, size and serial number with a random value kept on this PC (a salted hash); the serial number itself is
  dropped.
- A saved health history that can't be read is kept as `drive-health.bad.json` and the page says so.

**Drives → Benchmark** (new tab)

- Four tests on one temporary file: reading and writing large blocks in order (1 MiB at a time) and small blocks
  at random places (4 KiB), each with one request at a time and then with several (8 for the tests in order; 4, 8,
  16 or 32 for the random ones). Each result has MB/s, requests a second, the average request time and, where
  enough requests finished, the time 50%, 95%, 99% and 99.9% of them stayed within.
- It never touches the bare drive. The file goes on a filesystem you pick (256 MiB, 1, 4 or 16 GiB; 5, 10 or 30
  seconds a test) and is removed when the benchmark ends, when you stop it and when Cinder closes.
- **Start…** opens a confirmation that states the free space needed, the most the run will write and about how
  long it takes; nothing runs until you confirm it. Cinder keeps part of the free space clear (a fiftieth of the
  filesystem, 1 GiB at least and 20 GiB at most) and refuses a file that doesn't fit, checking again as the
  file is made. Each write
  test stops at a limit (four times the file, between 4 and 32 GiB), so a fast drive isn't written to for the
  whole time.
- Reads and writes go past the system's cache, and every test is held against the drive's own counters. A figure
  memory helped with is marked **Cached**; one Cinder couldn't check is marked **Not verified**. Other notes say
  when other programs were using the drive, when the drive reached its warning temperature, when a test ended at
  its write limit, and that the filesystem was nearly full, encrypted, on USB, across several drives,
  copy-on-write or compressed.
- Live figures while it runs. **Stop** ends it at once and keeps no result. One heavy job at a time: a benchmark
  doesn't start during a stress test or a format, and neither of those during a benchmark.
- The last 100 runs are kept: open one, or tick up to four to compare. The comparison says what differs between
  their set-ups. A results file that can't be read is kept as `benchmark-results.bad.json`.
- Only the filesystems on the drives in the list are offered, so network and shared folders, filesystems that live in
  memory, RAM disks and disc drives never appear. Listed but not usable, with the reason: a read-only filesystem, and
  on Linux one a helper program handles (FUSE, such as NTFS through ntfs-3g). Where this user may not create files
  Cinder says so and never asks for more rights.
- If the PC sleeps during a run, the run ends without a result. A file that a power cut or an unplugged drive
  left behind is removed the next time Cinder sees that drive.

**Drives → Activity** (new tab)

- For one drive or all together: read and write speed, operations per second and response time, over the last
  hour, 24 hours, 7 days, 30 days or dates you type.
- **Totals** for each drive in the range: read, written, fastest read and write, response time, time busy and
  **Operations waiting** (how many reads and writes were waiting on the drive or under way, on average).
- **Slow response periods**: stretches where a busy drive's average response time stayed above a line for its
  kind for 30 seconds or more (NVMe: 5 ms reads, 50 ms writes; SATA SSD: 10 and 100; hard drive: 50 and 200;
  others: 100 and 1,000). The page says this is Cinder's own rule of thumb, not a standard and not a fault report.
- **Programs**: which programs are reading and writing right now, and, in a saved range, the three busiest
  programs of each busy minute. Linux counts the bytes that reached a drive, for your own programs only. Windows
  counts everything a program reads and writes (files, network and devices together). Neither system says which
  drive a program used, and the page says all of this. A program that moved only a few bytes reads "under 1
  KB/s", not 0.
- The last hour is always there, from memory, so it only has what Cinder has read since it started. Until Cinder
  has run for an hour, the graph and the totals are headed "Since Cinder started 12 min ago", and a line says
  that what was recorded before is under the longer ranges. Those come from what Cinder keeps of each minute while it
  is open: for 30 days, 90 days (the default) or a year, or not at all. Older months are thinned to 15-minute
  points, and a month is deleted whole, when Cinder starts, once all of it is past the limit and enough newer months
  are saved. It writes every five minutes and when the window closes.
- What a drive doesn't report reads "Not reported", never zero, and times Cinder wasn't running are gaps.
- Each drive's temperature is saved with it every ten minutes; the Health page's longer temperature graphs come
  from there.
- A drive plugged in or pulled out while Cinder runs is now found without a restart, on every page.

**Games** (new page)

- **Library**: the games installed on this PC, read from the launchers' own files: Steam on Linux and Windows
  (every library folder, on every drive), Epic Games, GOG Galaxy and the Xbox app on Windows, Heroic and Legendary
  on Linux. Tools, add-ons and other software are left out, and an install two launchers know is listed once.
  A game installed twice, in two folders, stays two entries, each labeled with its launcher and drive.
  - Tiles with the game's cover where the launcher keeps one on the PC (Steam, and Xbox games with a PNG logo);
    the others get a tile with the name. Search, sort, and filter by launcher or drive.
  - **Add game** for anything else: type its folder or program file, or pick a program that is running, and add
    it as a new game or as part of one in the library (two games of one name are told apart by launcher and
    drive; hidden games aren't offered). Any game can be renamed or hidden (a hidden game gets no sessions); one
    you added can be removed. No file is touched.
  - A game installed or removed while Cinder runs shows within about a minute, or at once with **Rescan**.
  - Not read, and the page says so: Heroic, Legendary, the EA app, Ubisoft Connect, Battle.net, Rockstar Games, Riot,
    Amazon Games and itch on Windows; Lutris, Bottles, itch, and Amazon games or games added by hand in Heroic on
    Linux.
- **Sessions**: while Cinder is open, a session opens once a library game has run for 15 seconds and closes 15
  seconds after it has gone. Its times and figures run from when the game was first seen to when it was last
  seen (Cinder looks every 5 seconds): the first seconds of play are in its averages, and the idle seconds after
  the game aren't. Frame rates and the drive's figures count from when the session opens.
  - Each keeps its start, end and length; the lowest, average and highest of the graphics card's usage, clocks,
    temperature, hotspot, memory temperature, power, fan and VRAM, the processor's usage, clock, temperature and
    power, each thread's average usage, and RAM (the page shows the averages and peaks, and graphs of usage,
    temperature, power, clock and memory, with the cores as one "Busiest core" line); how long each part was held back
    and by what, with the session's events in the thermal history a click away; and what it ran on (hardware, drivers,
    system, the tune and processor profile, the screens' modes, the drive the game is on and what was read from and
    written to that drive meanwhile).
  - **Frame rates, Windows only**: average FPS, 1% low, 0.1% low and frame-time percentiles, counted from Windows'
    own record of every frame, with nothing put inside the game. They need the same one-time permission as the
    overlay's FPS counter; the Sessions tab offers it. Linux has no reliable way to count another program's
    frames, so sessions there say "FPS not recorded" and why. A missing figure is never shown as 0.
  - A game's own view: total time played, its sessions, one session's figures and graphs, and two sessions side
    by side with the difference. The Sessions tab lists every session (newest, longest, by game or highest FPS)
    and what is playing now.
  - Sessions are only recorded while Cinder runs. A game still running when Cinder closes is kept up to that
    moment and marked cut short; a crash or a killed Cinder loses the last minute at most.
  - The last 500 sessions are kept. Delete one, clear one game's, or clear them all.

**Settings → History and recording** (new card)

- **Drive activity**: Off, 30 days, 90 days or 1 year. Off keeps nothing new and deletes nothing; a shorter time
  removes older history when Cinder next starts.
- **Programs using the drives**, **Game sessions**, **Frame rates in game sessions** (Windows) and **Health
  alerts**. Everything is on to begin with, and each line says that Cinder never sends what it keeps anywhere.

**Also**

- Test reports and bug reports include the throttle readings, the thermal history and stress results, with game
  names and the profile names you typed removed.
- They now also include the saved drive health readings and benchmark results, with the drives' keys blanked, and
  a few counts (drives read and their verdicts, saved benchmark runs, how many activity files there are and their
  size). The drive activity history, the game library and the game sessions are never put in a report.
- Fixed: on a PC whose computer name is just its system's name (a SteamOS PC is named "steamos"), reports
  replaced the system's name with "<computer>" everywhere. Such a name identifies nobody and is now left in.
- The sidebar's status lines (a running stress test, benchmark or recording) stay in sight in a window too short
  for the whole page list, where the list scrolls to make room. Only a very short window still drops them.
- A drive can't be formatted while a benchmark or a stress test is running.
- Page shortcuts: Ctrl+1 to Ctrl+9 now open Overview, Performance, Processes, Sensors, Network, Thermal history,
  System, Display and Drives. System, Display and Drives each moved up a number since Beta 0.19.2, and each key now
  stays with its page. Games, Health, Tuning, Stress test and Game overlay have no number key.
- Fixed: in the dark theme the shadow under the box that follows the pointer over a graph was far too faint.
- The apply message now reads "Tune applied".

**Changed since pre-release 4**

- Keybinds can be changed: see above.
- Cinder calls itself "Cinder Beta" again, as it will until 1.0.0. Pre-releases 2 to 4 left the word out.

**Fixed since pre-release 3**

- Linux: canceling the password prompt after **Apply** no longer brings up a second one (seen on Ubuntu 22.04). Cinder
  says that the settings are saved but not applied yet.
- Linux, after an update from Beta 0.19 and before **Set up…**: the Processor tab no longer calls your own limits the
  motherboard's after you chose **Stock settings** and canceled the password prompt.

**Changed since pre-release 2**

- Overview: the graphics card's core clock is always in whole MHz ("2,647 MHz", not "2.65 GHz"). The VRAM clock has
  its own figure below, just as large. Each has the highest since Cinder started under it.
- The Network page moved from Monitor to **Hardware** in the sidebar. Ctrl+5 still opens it.

**Fixed since pre-release 1**

All of Cinder was gone through again after pre-release 1, and more than 350 things were fixed. These are the ones you may
have met; some are older than pre-release 1. The fixes passed the automatic tests on the Linux PC and in the Windows
virtual machine. On the Linux PC the readings, the stress tests, the drive benchmark, the drive activity and a game
session with a stand-in program were run too. **No tune, fan speed or power limit has been written to real hardware by
the new code yet**, and it hasn't run on NVIDIA or Intel graphics, a Ryzen, a laptop, a Steam Deck, a PC with two
graphics cards, or Windows with a real graphics card.

- **Linux: click Set up… once more**, also if you did so for pre-release 1. The background service changed again, and
  its fixes below only work after that. Cinder asks for it by itself; until then the service that is running keeps
  your tune and fans going.
- **Tuning and fans**
  - Case fans (Linux): a fan Cinder ran at 100% goes back to the motherboard's control when it should. If the fan
    driver refuses, the fan runs at full speed instead of staying at a low one, and the Case fans tab says so. The
    motherboard's own fan settings can't get lost any more through a full disk, a crash or a failed reading, and a fan
    already given back is left to other programs. Your rules apply again within about 10 seconds of the PC waking up,
    also to a fan the BIOS puts back at a fixed speed. A fan that had a fixed speed before Cinder goes to full speed
    when it's given back, until the PC restarts, and the tab says so.
  - When saved processor settings are no longer in force, for example after a change of Windows power plan, there is an
    **Apply again** button. It warns you if it also brings back graphics clocks and voltage held back after a crash.
  - From your next Apply on, an AMD tune belongs to the card it was made for: after you swap the card, none of its
    graphics card settings are applied until you choose to use the old tune or start from stock. Processor and case fan
    settings still are. A new NVIDIA tune always goes to the card you made it for. In a PC with a Radeon and an NVIDIA
    card, Stock settings and presets change only the card you're looking at, and the Graphics tab says which one that
    is. The System page no longer shows one card's power limit under the other's name.
  - After a crash, clocks and voltage now also stay at stock where that was missed: an AMD tune that freezes a Windows
    PC the first time it is applied, a PC whose clock was wrong, and Cinder or its NVIDIA tuning removed and set up
    again. On Windows a clock correction is no longer taken for a crash.
  - What you didn't tune is left alone: with no graphics card settings saved, the Linux service doesn't touch the
    card, and applying a tune without processor settings no longer changes boost or the energy preference.
  - Linux laptops: checking the tune no longer wakes a sleeping AMD graphics card, and the tune isn't lost when the
    card sleeps. The tune guard no longer pauses itself after a few sleeps in a day, or over a limit the BIOS locks.
  - Linux: Apply no longer reports problems that aren't there on RX 6000 and older cards and on Ryzen processors. RX
    400/500 and Vega 56/64 no longer show a clock control that did nothing. Graphics built into a Ryzen processor or a
    Steam Deck are no longer tuned: the power profile and power limit Cinder offered for them are gone.
  - Linux: with an encrypted home folder, your tune is applied shortly after you log in. On Ubuntu 22.04 and similar
    systems, Apply asks for your password instead of failing. Cinder says why setup failed, or that the service stopped.
  - A graphics fan curve that would slow the fan as the card gets hotter is refused, and settings the card refused are
    listed on the Graphics tab. After an update, the Processor tab no longer shows your own tune as Stock. Windows:
    Cinder says that applying an AMD tune resets AMD Software's Tuning page.
- **Readings**
  - Thermal history (Linux): an RX 7900 XTX with its hotspot at 100 to 106 °C is no longer recorded as throttling. On
    both systems the breaks within an event no longer count as throttled time, and an event keeps its full length when
    you close Cinder during it. Events saved before keep their old figures. Linux: plugging in a drive no longer ends an
    event or blanks the fan speeds.
  - A drive at its warning temperature is no longer called throttled: Cinder says it may be slowing down. Choosing
    another graphics card starts its peaks, averages and graphs afresh. The Power chart no longer calls the graphics
    card's power alone the PC's total.
  - Windows: graphics card usage no longer reads too high on cards with several engines of one kind, network speed no
    longer counts twice with Hyper-V or some VPNs, Swap shows what is really in the page file, clocks are right on
    processors with P-cores and E-cores, and processors with more than 64 threads are shown in full.
  - Linux: Intel graphics usage shows a dash instead of 0% where the kernel doesn't report it. Readings for each core
    are right when some cores are switched off, a stopped case fan reads 0 RPM instead of disappearing, and network
    traffic includes adapters plugged in later. A laptop's graphics card that slept when Cinder started shows its
    readings once it wakes.
  - Processes: Linux shows each program's graphics use on newer Intel graphics, and says so where the driver doesn't
    report it (NVIDIA) instead of showing 0%. End process can no longer hit a different program when the one you
    picked has already closed. On Windows it now also ends programs without a window.
- **Drives and health**
  - A PC that starts with its date far in the future no longer loses its whole drive activity history. The longer
    ranges no longer jump to the top every few minutes, and their times are right across a summer or winter time
    change. The Activity page says so when Cinder can't tell your drives apart after a restart.
  - Formatting on Linux: Cinder stays open until the drive is done, so it isn't left without a filesystem, a drive
    can't be formatted while Cinder can't see what is mounted, and eMMC boot areas and hidden NVMe entries are no
    longer offered. Clicking Format on a drive that has stopped answering no longer freezes Cinder.
  - Health: a drive plugged in shows as soon as it does on the Drives page, the wear history no longer misses days or
    stops after the PC's clock was wrong, and a critical drive isn't announced again after one failed reading.
    Windows: corrected memory errors are still counted when the event log already holds 1,000 of them.
  - Saved benchmark and stress test results that can't be read are never written over.
- **Games and sessions**
  - A session stays with the graphics card it started with, so picking another one in Settings no longer mixes two
    cards' figures. A game you quit just before closing Cinder is no longer marked as cut short, and a change made in
    the library just then is kept.
  - Linux: a game on a filesystem spread over several drives says "Not known" instead of naming one of them, and
    another Windows program started from a game's folder no longer counts as that game. Windows: a game that starts
    with Direct3D and then draws with Vulkan or OpenGL keeps its frame rates.
  - Adding an AppImage no longer turns its whole folder into that game. One you added with pre-release 1 keeps doing
    so until you remove it and add it again.
  - Epic, GOG, Heroic and Legendary games on a drive you connect later show up by themselves, and a damaged cover
    picture can no longer close Cinder.
- **Stress tests and benchmark**
  - Windows no longer goes to sleep by itself during a stress test or a drive benchmark. On Linux a stress test ends
    as stopped when the PC sleeps, and the page tells you to turn automatic sleep off for long tests.
  - The graphics test no longer starts on a PC with two graphics cards Cinder can't tell apart, where it might have
    watched the wrong one's temperature. Picking another card in Settings stops it, and a test that can't run says
    why. Linux: it also stops for safety when a card that was asleep wakes up for the test and gives no temperature.
  - Windows: the benchmark's write tests now use the drive's own cache, as on Linux. **Write results from pre-release
    1 on Windows don't compare with new ones.** On both systems, figures in doubt are marked in comparisons and past
    runs too.
  - Linux on Ryzen: the single-core test runs on the core that boosts highest, so its score may differ from before. The
    list of past tests shows the full start time in the smallest window too.
- **Display and overlay**
  - Linux: removing the overlay, or Cinder, puts your own MangoHud settings back.
  - Linux: the game overlay no longer shows "0 W" when the processor's power isn't known. Total power is right with
    AMD graphics built into the processor, and left out with NVIDIA and Intel cards, where it can't be read. An
    overlay you set up with an older version is brought up to date at the first start: you don't have to click Apply
    again. If Cinder's settings get damaged, the overlay layout in your games stays until you apply a new one.
  - The Display page goes by the refresh rate in use: a 144 Hz monitor left at 60 Hz is no longer called "inside the
    range" at 100 FPS. Linux shows the range of more DisplayPort monitors with AMD graphics.
- **The window and settings**
  - A damaged settings file is no longer silently replaced: Cinder tells you and keeps the old one as
    `settings.bad.json`. It then records no drive activity and no game sessions and doesn't look for updates until you
    turn them on again. Settings, tunes and histories also survive a freeze or power cut right after they were saved.
  - Names in Chinese, Japanese, Korean, Arabic and other scripts are drawn instead of empty boxes (except in safe mode),
    also in the Windows overlay, and so are symbols and emoji in Cinder's window.
  - The window opens at the size you left it, and minimizing it right after the start no longer leads to safe mode.
    Linux: "Try normal mode" really goes back to drawing with the graphics card.
  - Linux: the processor's temperature alert starts at 100 °C for new users (it was 95 °C). If you already have
    settings, yours stays as it is. Temperature alerts are now ordinary notifications, no longer marked as urgent. The
    alert for a drive that turns critical still is.
  - Windows: Open at login shows off when Task Manager has disabled it, and "Open GitHub issue" opens your browser
    instead of the Documents folder.
- **Updates and installing**
  - The check at start tries again, up to three times, when the network is still coming up. Settings → Updates shows
    the date of the last check, and Cinder's own version number no longer has the word Beta in front.
  - Linux: after installing you can delete the download while Cinder is still open, and Install no longer says
    "Installed" when the download is already gone. Windows: uninstalling puts an AMD card that Cinder tuned back to
    its defaults, and leaves NVIDIA tuning alone if another Windows account set it up.
  - The downloads now include the licenses of every font, icon set and library built into Cinder.
- **Using less power** (Linux): on boards such as the ASUS one tested, asking the fan chip was the largest part of what
  Cinder used with its window open. It now asks a fifth as often, except on the Tuning, Sensors and Game overlay pages.
  On that PC Cinder took 1.6% of one processor core with its window open, where pre-release 1 took 3.4%.
  Minimized it takes about 0.3%, as before. The background service wakes once a second instead of ten times. Cinder
  needs about 105 MB of memory instead of 97 MB; the extra is fonts for Chinese, Japanese, Korean and emoji.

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
  background, rounded corners, text outline and colors. Turn it on at the top of the page; Alt+Shift+F9 hides and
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
- Processor tuning on Linux: on processors with favored cores that clock higher than the rest, applying a tune no longer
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
- The taskbar and app menu should now show the new ember logo after an update, without signing out: installing now
  tells KDE and GNOME that the icon changed (before, Plasma kept the old icon until you signed out), and the Windows
  installer tells Explorer to refresh its icons.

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

- Linux: Cinder draws its own title bar, in its own light or dark colors, as part of the page header, with no app
  icon in it. Minimize, Maximize and Close sit at the right end of the header; drag the top of the window to move
  it, double-click there to maximize, and drag an edge or corner to resize. KDE's own title bar is gone, and with
  it the window's shadow and the right-click window menu (Alt+F3 still opens that menu on KDE). Windows keeps its
  own title bar. So far only seen in screenshots, not yet on a real desktop.
- New logo: a pulse in ember colors on a dark purple tile, in the sidebar and as the app's icon.
- Overview: Cooling, Disk and Network are separate cards. Disk lists every drive with its read and write speed and
  its temperature (drive temperatures moved here from Temperatures). Network shows the busiest connection: Wi-Fi or
  Ethernet, its link speed, the adapter's name and download and upload speed. The Power card's graph is drawn in
  Total power's color from the Performance page.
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
  resolution, refresh range, variable refresh (FreeSync, HDMI VRR), HDR and color support, read from the
  description the monitor sends (its EDID); and how it's running now: port, current mode, HDR on or off, plus scale
  and variable refresh on KDE Plasma, and bits per color and color format on Windows. Linux reads the kernel's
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
  label with no colored fill.
- Overview: a long fan name is cut short with "…" so its speed always shows, and the cooling columns no longer move
  when a fan reaches 100%.
- KDE Plasma (Wayland): with Cinder set to Light or Dark, the title bar always uses Breeze Light or Breeze Dark, so it
  matches the window as soon as the desktop's theme changes, and on desktops with dark title bars over light windows.
- The keyboard focus ring in the sidebar follows the bigger bubble.

## 3.0.0-beta.10

- No more violet: buttons, switches and sliders are black or white (the opposite of the window), highlights are gray,
  and the logo is gray. The processor stays blue; the graphics card wears its maker's color: red for AMD, green for
  NVIDIA, teal for Intel (Intel's own blue would look like the processor's).
- Overview: memory and swap, with a 3-minute chart, moved up beside temperatures and power; cooling moved down beside
  disk and network, with the fans in columns.
- Sidebar: the page you're on and the one under the pointer get a slightly bigger bubble.
- KDE Plasma (Wayland): the title bar follows Cinder's Light or Dark setting. It used to stay in the desktop's colors.
- Button and option labels use their intended colors: white on red for warnings, gray for quieter buttons and
  unselected options until you point at them. They were always drawn in the plain text color.

## 3.0.0-beta.9

- New look: a violet accent, the Geist typeface, fewer text sizes, a darker dark mode and brighter chart colors.
- Light mode, and a System setting that follows the desktop's light or dark choice (Settings → Appearance).
- Overview: Processor and Graphics come first, then temperatures, cooling and a smaller power card, then memory,
  disk and network together at the bottom. A temperature turns red only while that part is thermal throttling, with an (i)
  that explains the likely causes. The GPU's memory temperature moved from its card to Temperatures.
- New Network page: a speed test with Cloudflare's speed test server (only when you start it; six connections at
  once, up to about 800 MB on a gigabit line), live traffic, and each adapter's address, router and link speed
  (Wi-Fi signal on Linux).
- Settings sits at the bottom of the sidebar. The selected page is no longer drawn in color, and focus rings only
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

<div align="center">

<img src="assets/cinder-256.png" width="112" alt="Cinder logo: a heartbeat line in orange and pink on a dark purple tile">

# Cinder

**See what your PC is doing, why it slows down, and tune it.**

A fast, native hardware monitor and tuner for Windows and Linux.<br>
Live sensors, drive health, game sessions, an in-game overlay, and controls for your graphics card, processor and fans.

[![Latest release](https://img.shields.io/github/v/release/Kryzillo/cinder?label=release&color=f97316)](https://github.com/Kryzillo/cinder/releases/latest)
[![Status: beta](https://img.shields.io/badge/status-beta-eab308)](#compatibility)
[![Windows 10 and 11, Linux](https://img.shields.io/badge/platform-Windows%2010%2F11%20%7C%20Linux-3b82f6)](#compatibility)
[![License: MIT](https://img.shields.io/badge/license-MIT-64748b)](LICENSE)

### [Download](#download) · [Releases](https://github.com/Kryzillo/cinder/releases) · [Documentation](#documentation-and-support) · [Issues](https://github.com/Kryzillo/cinder/issues)

</div>

<img src="assets/readme/overview.png" width="100%" alt="Cinder's Overview page: processor and graphics card temperature, usage, power and clocks, a load bar for every thread, memory, total power, fans, drives and network">

<p align="center"><sub>Every picture on this page is Cinder on real PCs: Linux, except the battery page, which is Windows 11.</sub></p>

---

## Compatibility

- **Windows**: Windows 10 version 1809 or newer, or Windows 11.
- **Linux**: glibc 2.34 or newer, such as Ubuntu 22.04, Debian 12, Fedora 35, RHEL 9 or SteamOS 3.5.
- **Hardware**: a 64-bit Intel or AMD processor (x86-64), with AMD, NVIDIA or Intel graphics.

Installing needs no administrator rights or root. Some readings and controls need a one-time setup, and Cinder asks first:
on Windows, processor temperature and power need the [PawnIO driver and Cinder's hardware service](docs/windows-driver/install.md);
on Linux, tuning needs a background service and the game overlay needs [MangoHud](https://github.com/flightlessmango/MangoHud).

**In beta** (off until you turn them on in **Settings → Experimental Features**)

- NVIDIA graphics card tuning, on Windows and Linux
- AMD graphics card tuning on Windows, for Radeon RX 5000 and newer
- Motherboard sensors (13 Nuvoton and ITE chips) and case fan control (8 Nuvoton chips) on Windows

**Not supported**

- macOS, ARM and 32-bit computers
- Tuning Intel graphics cards, or AMD graphics built into a processor
- Processor temperature and power on Windows with AMD processors older than Ryzen
- Case fan control on Linux without a Nuvoton `nct6775` chip
- The overlay over games in exclusive fullscreen on Windows
- Frame rates on Linux for games that Steam didn't start, or with Steam's Flatpak or Snap

Cinder itself is in beta and has run on only a few PCs so far. The
[support matrix](SUPPORT_MATRIX.md) lists what was tested, and a [test report](TESTING.md#4-send-me-a-test-report) from your PC helps a lot.

---

## Latest update

### Cinder Beta 0.22.0

Released January 1, 2027. Frame rates and processor temperature on Windows are much easier to set up.

- **Windows setup program**: it can turn on frame rates and install the driver for processor temperature and power. Untick what you don't want.
- **Frame rates on Windows**: one switch, without signing out.
- **Update checks every 12 hours** while Cinder is open.
- **Fixed**: AMD graphics card crashes on Linux are described correctly, and the thermal history on Windows checks whether a limit is real.

**Experimental**

Motherboard sensor monitoring and case fan tuning on Windows is in Beta. Use at your own risk.

**[View all releases and full changelogs](https://github.com/Kryzillo/cinder/releases)**

---

## Features

### Performance monitoring

Graphs of power, temperature, usage, clocks, memory, drives, network and every fan, over the last minute to the last hour.
Record the main readings to a CSV file, or see which programs are using the processor, memory and graphics card.

<img src="assets/readme/performance.png" width="100%" alt="The Performance page with graphs of processor and graphics card power, temperature, usage and clocks over the last 5 minutes">

### Hardware sensors

Every sensor your system offers, grouped by part, with its current, lowest and highest value. Fans can be renamed, and
search finds any sensor.

<img src="assets/readme/sensors.png" width="100%" alt="The Sensors page listing processor core temperatures, graphics card clocks, voltage, power and temperatures, and the motherboard's temperatures and voltages">

### Games and performance history

Your installed games in one library, with time played and a **Play** button. While Cinder is open, it records a session when
you play: temperatures, power and clocks, and after a one-time setup also average FPS, 1% and 0.1% lows (on Linux only for
games started by Steam). Compare two sessions, or let Cinder tell you when a game has become slower.

<img src="assets/readme/games-library.webp" width="100%" alt="The game library with covers, time played and last played. Pointing at Counter-Strike 2 shows its last session's FPS, usage and temperatures above a Play button">

<img src="assets/readme/game-session.png" width="100%" alt="Graphs of one recorded game session: frame rate, frame time, graphics card and processor usage, and temperatures from start to end">

Finds games from Steam, Epic Games, GOG Galaxy, the Xbox app, Roblox, Minecraft and the Battlestate Games launcher on Windows,
and from Steam, Heroic, Legendary, Sober and the Minecraft launcher on Linux. You can add any other game yourself.

### Game overlay

Pick the readings, their order, colors, size and position, with a live preview. Any sensor can be a line of its own.

<img src="assets/readme/game-overlay.png" width="100%" alt="The Game overlay editor: ready-made layouts, profiles and the readings to show, next to a preview of the overlay on an example scene">

<img src="assets/readme/overlay-in-game.webp" width="100%" alt="The overlay in the corner of a shooter on Linux: graphics card usage, temperatures, clock and power, processor usage, temperature and power, total power, memory, 54 FPS, a frame time graph and the resolution">

On Windows, Cinder draws the overlay in its own window and puts nothing inside the game. On Linux, MangoHud draws it, also in
Steam's Game Mode.

### Graphics card, processor and fan tuning

Set power limits, clocks, voltage and fan curves. Nothing changes until you click **Apply**, graphics card values stay inside the
range the card reports, and **Stock** loads the original settings again.

<img src="assets/readme/tuning-graphics.png" width="100%" alt="Graphics card tuning on a Radeon RX 7900 XTX: sliders for power limit, core clock, memory clock and voltage offset next to a fan curve editor">

Case fans can follow the processor, the graphics card, or whichever is hotter. They go to full speed if either reaches 90 °C.
On Windows, NVIDIA is the only graphics card they can follow or react to.

<img src="assets/readme/tuning-fans.png" width="100%" alt="Case fan tuning: two fans with their own temperature curves, one following the processor and one the graphics card">

These pictures show Linux; controls differ by card and system. Tuning can crash games or freeze the PC, so change one thing at a
time, in small steps. [Tuning in detail](docs/user-guide.md#tuning)

### Stress testing

Load the processor or the graphics card for 1 to 60 minutes and watch temperature, clock, power and score. Cinder says whether
the part is being held back, if your hardware reports it, and stops at a temperature you choose wherever it can read one.

<img src="assets/readme/stress-test.png" width="100%" alt="A processor stress test running, with time left, temperature, clock, power, score and live graphs">

### Health and diagnostics

See a drive's wear, temperature limits and errors before they become a problem. Cinder also covers batteries, error-correcting
memory, and the crashes and errors in your system's logs.

<img src="assets/readme/drive-health.png" width="100%" alt="The health of a Samsung SSD 980 PRO: 1% of its lifetime used, 28.5 TB written, temperature limits and no errors">

<img src="assets/readme/battery-windows.png" width="100%" alt="The Battery page on a Windows laptop: 95% charged, 23.4% wear, 72.8 Wh full charge of the original 95 Wh, voltage and time on battery">

**Thermal history** keeps a record of when your processor or graphics card was held back, for how long, and which
game was running. It needs hardware that reports this; AMD desktop processors don't.

<img src="assets/readme/thermal-history.png" width="100%" alt="The Thermal history page: neither part is throttling now, and one 4-second graphics card event is on the record">

### Drives and storage

Every drive with its partitions and live activity, the link speed of NVMe drives, a history of what was read and written, and a benchmark that
uses a temporary file instead of touching your data. Removable and spare drives can be formatted, after a confirmation.

<img src="assets/readme/drive-activity.png" width="100%" alt="Drive activity over the last 24 hours: read and write speed and operations per second for all drives">

### Network diagnostics

A speed test, live traffic, and a latency monitor that shows jitter, lost answers and interruptions, so you can tell whether
the lag is your network.

<img src="assets/readme/network-latency.png" width="100%" alt="The latency monitor timing 1.1.1.1 and 8.8.8.8, with average, lowest and highest time, jitter, loss and a graph for each">

[Every feature in detail](docs/user-guide.md)

---

## Download

**Cinder Beta 0.22.0** · [Release page](https://github.com/Kryzillo/cinder/releases/tag/v0.22.0) ·
[Latest release](https://github.com/Kryzillo/cinder/releases/latest) ·
[All releases](https://github.com/Kryzillo/cinder/releases) ·
[Checksums](https://github.com/Kryzillo/cinder/releases/download/v0.22.0/SHA256SUMS.txt)

If Cinder is already open, quit it first (Ctrl+Q).

### Windows

- **[Installer](https://github.com/Kryzillo/cinder/releases/download/v0.22.0/Cinder-0.22.0-Setup-x64.exe)** (recommended): run it. Windows asks for permission only for the two extras, which you can untick.
- **[Portable ZIP](https://github.com/Kryzillo/cinder/releases/download/v0.22.0/Cinder-0.22.0-windows-x64-portable.zip)**: unpack it and open `cinder.exe`.

Cinder isn't code-signed yet, so Windows may say "Windows protected your PC". Click **More info**, then **Run anyway**.

**Remove it** in Cinder under **Settings → Troubleshooting**, or in Windows under **Settings → Apps**.
[Removing a portable copy](docs/user-guide.md#installing-and-removing)

### Linux

- **[Cinder-0.22.0-linux-x86_64.tar.gz](https://github.com/Kryzillo/cinder/releases/download/v0.22.0/Cinder-0.22.0-linux-x86_64.tar.gz)**: unpack it, open `cinder` and click **Install**. Or use a terminal:

```bash
tar -xzf Cinder-0.22.0-linux-x86_64.tar.gz
cd Cinder-0.22.0-linux-x86_64
./install.sh
```

Don't use `sudo`: Cinder installs for your account only.

**Remove it** in Cinder under **Settings → Troubleshooting**, or with `~/.local/share/cinder/cinder --uninstall`. That also removes the background service.

### Check your download

Put [SHA256SUMS.txt](https://github.com/Kryzillo/cinder/releases/download/v0.22.0/SHA256SUMS.txt) next to the file you downloaded.

On Linux, this should print `OK`:

```bash
sha256sum -c --ignore-missing SHA256SUMS.txt
```

On Windows, compare this with the line in the file:

```powershell
Get-FileHash .\Cinder-0.22.0-Setup-x64.exe
```

The checksums are also [signed with Cinder's own key](docs/release-signing.md#checking-a-download-by-hand). Cinder checks that
signature before it installs an update.

**Pre-releases** are for testing and can have more bugs. Cinder only offers them if you turn on **Download pre-release versions**
in Settings.

---

## Building from source

You need Rust 1.95 or newer, plus a C toolchain on Linux (`build-essential` on Debian and Ubuntu) or the Visual Studio C++
build tools on Windows.

```bash
git clone https://github.com/Kryzillo/cinder.git
cd cinder
cargo build --release
cargo test
```

The program is `target/release/cinder`, or `target\release\cinder.exe` on Windows. Packages go to `dist/`:

- **Linux**: `packaging/package-linux.sh`
- **Windows**: `packaging\windows\package.ps1`, with Inno Setup 6.3 or newer. Run `packaging\windows\pawnio-modules.ps1` before
  building if you want the hardware service to read sensors.

[More about building and how the code is organized](docs/building.md)

---

## Documentation and support

- **Using Cinder**: [User guide](docs/user-guide.md) · [Windows hardware service and PawnIO](docs/windows-driver/install.md)
- **Compatibility**: [Support matrix](SUPPORT_MATRIX.md) · [Testing guide](TESTING.md) · [Windows hardware support](docs/windows-driver/support.md)
- **Changes**: [Releases](https://github.com/Kryzillo/cinder/releases) · [Changelog](CHANGELOG.md) · [Release plan](RELEASE_PLAN.md)
- **Trust**: [Privacy](docs/privacy.md) · [Code signing policy](#code-signing-policy) · [Release signatures](docs/release-signing.md)
- **Development**: [Building and code layout](docs/building.md) · [Windows hardware design](docs/windows-driver/README.md)

**Found a bug?** [Open an issue](https://github.com/Kryzillo/cinder/issues) with what you did, what happened and your hardware.
**Create test report** on the System page collects the details for you.

### Privacy

Cinder needs no account. It makes two connections by itself, and you can turn both off: it asks GitHub for updates (at the start and every 12 hours), and on
Windows it fetches missing covers of Epic Games games from Epic. [What Cinder stores and sends](docs/privacy.md)

### Code signing policy

Cinder's Windows files aren't code-signed yet, so Windows shows an unknown publisher. Planned, once SignPath Foundation
accepts the project: free code signing provided by [SignPath.io](https://about.signpath.io), certificate by
[SignPath Foundation](https://signpath.org).

- Committer, reviewer and approver: [Kryzillo](https://github.com/Kryzillo). Changes from anybody else are reviewed before
  they are merged, and every release is approved by hand.
- Only files built from this repository by its public [GitHub workflow](.github/workflows/build.yml) are signed.
- What Cinder sends, and to whom, is on the [privacy page](docs/privacy.md). Privacy policies of the services it can contact:
  [GitHub](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement),
  [Epic Games](https://www.epicgames.com/site/privacypolicy), [Cloudflare](https://www.cloudflare.com/privacypolicy/).
- Cinder changes hardware and system settings only when you turn that on or click Apply. [Updating](docs/user-guide.md#updating) and
  [Installing and removing](docs/user-guide.md#installing-and-removing) say how it is updated and removed.

---

## License

MIT. The bundled Geist font is under the SIL Open Font License (`assets/fonts/Geist-LICENSE.txt`). The Windows version
contains three unchanged modules of the PawnIO project, which are under the LGPL 2.1 or later. The licenses of all
fonts, icons, libraries and modules built into Cinder are in [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt),
which is in every download.

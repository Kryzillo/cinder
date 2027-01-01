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

<p align="center"><sub>Every picture on this page is Cinder Beta 0.21.4 running on a real Linux PC.</sub></p>

## Compatibility

Cinder is in **beta**: it is written for a wide range of hardware, but has run on only a few PCs so far.
The [support matrix](SUPPORT_MATRIX.md) lists exactly what was tested, and [TESTING.md](TESTING.md) shows how to help.

### What you need

| | Windows | Linux |
|---|---|---|
| **System** | Windows 10 version 1809 or newer, or Windows 11 | glibc 2.34 or newer: Ubuntu 22.04, Debian 12, Fedora 35, RHEL 9, SteamOS 3.5 and later |
| **Processor** | 64-bit Intel or AMD (x86-64) | 64-bit Intel or AMD (x86-64) |
| **Graphics** | AMD, NVIDIA or Intel | AMD, NVIDIA or Intel |
| **To install** | No administrator rights | No root |

### What works where

| | Windows | Linux |
|---|---|---|
| **Graphics card, memory, drives, network, displays** | Supported | Supported |
| **Processor temperature and power** | Supported with [PawnIO](https://pawnio.eu/) and Cinder's hardware service. Run on one Intel laptop. AMD Ryzen untested, older AMD unsupported | Supported. Power needs the background service on most PCs |
| **Motherboard sensors, fan speeds** | Experimental: 13 Nuvoton and ITE chips, with PawnIO | Supported where Linux has a driver for the board's chip |
| **Case fan control** | Experimental: 8 Nuvoton chips, with PawnIO | Supported on boards with a Nuvoton `nct6775` chip |
| **Drive health, drive benchmark** | Supported, little tested so far: one laptop's NVMe drive and a virtual machine | Supported |
| **AMD graphics card tuning** | Beta, for Radeon RX 5000 and newer | Supported, except graphics built into a processor |
| **NVIDIA graphics card tuning** | Beta | Beta |
| **Intel graphics card tuning** | Unsupported | Unsupported |
| **Processor tuning** | Boost and maximum clock | Boost, maximum clock, energy preference; power limits on Intel |
| **Game overlay** | Supported in borderless and windowed games | Supported through [MangoHud](https://github.com/flightlessmango/MangoHud) |
| **Frame rates in game sessions** | Supported after a one-time permission | Games started by Steam (not its Flatpak or Snap), after a one-time setup |

ARM and 32-bit computers and macOS are unsupported.

<details>
<summary><b>What the labels mean</b></summary>

- **Supported**: finished and on by default, or ready once its service is set up. It doesn't mean every model was tried.
- **Beta**: works, but confirmed on very few PCs. Off until you turn it on.
- **Experimental**: only checked against simulated hardware, never on a real board. Off until you turn it on. Cinder's
  settings mark these "(beta)" too.
- **Untested**: written for this hardware, but not physically validated.
- **Unsupported**: Cinder doesn't do it.

Beta and experimental features are under **Settings → Experimental Features**. Nothing in this version is labeled alpha.

</details>

<details>
<summary><b>Optional extras: drivers, services and permissions</b></summary>

Monitoring starts without any of these. Cinder asks before it sets anything up.

**Windows**
- **PawnIO and Cinder's hardware service** read the processor's temperature and power, and the motherboard's sensors.
  You install PawnIO yourself. Windows asks an administrator for that, and when you set up, change, update or remove the
  service. [Setup guide](docs/windows-driver/install.md)
- **FPS permission**: needed for frame rates, in the overlay and in game sessions. Approve it once, then sign out and in.
- **NVIDIA tuning** sets up a background task with one permission prompt.

**Linux**
- **Background service** (systemd, one password prompt): graphics card, processor and fan settings, and processor power.
  Tuning an AMD card also needs a boot option and one restart.
- **MangoHud** draws the game overlay.
- **UDisks2** gives full drive health, `curl` the speed test and updates, and `notify-send` alerts. Most desktops have
  all three.

</details>

<details>
<summary><b>Hardware Cinder has run on</b></summary>

- **SteamOS**: Intel Core i7-12700KF, Radeon RX 7900 XTX, ASUS TUF GAMING Z690-PLUS WIFI D4 (Nuvoton NCT6798D).
- **Windows 11 laptop**: Intel Core i7-12800HX with Intel graphics.
- **Reported by testers**: AMD tuning on Windows with a Radeon RX 7800 XT, and tuning with an NVIDIA card.

Other hardware is untested. A [test report](TESTING.md#4-send-me-a-test-report) from your PC helps a lot.

</details>

## Latest update

### Cinder Beta 0.21.4

Released December 31, 2026. The game library can now start your games, and it finds more of them.

- **Play from Cinder**: point at a cover to see your last session's FPS, usage and temperatures, then click **Play**.
- **More games found**: Roblox, Minecraft: Java Edition and, on Windows, Escape from Tarkov and Arena.
- **Sessions open in place**, and the library starts with what you played last.
- **Fixed**: on Windows, games whose anti-cheat hides them from other programs could be missed.

> [!WARNING]
> Case fan control and motherboard sensors on Windows are experimental and have never run on a real board. Leave them off
> on a PC you depend on, and never use fan control on a pump.

**[View all releases and full changelogs](https://github.com/Kryzillo/cinder/releases)**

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
games started by Steam). Compare two sessions, or let Cinder tell you when a game has become
slower than it used to be.

<img src="assets/readme/games-library.webp" width="100%" alt="The game library with covers, time played and last played. Pointing at Counter-Strike 2 shows its last session's FPS, usage and temperatures above a Play button">

<img src="assets/readme/game-session.png" width="100%" alt="Graphs of one recorded game session: frame rate, frame time, graphics card and processor usage, and temperatures from start to end">

Finds games from Steam, Epic Games, GOG Galaxy, the Xbox app, Roblox, Minecraft and the Battlestate Games launcher on Windows,
and from Steam, Heroic, Legendary, Sober and the Minecraft launcher on Linux. You can add any other game yourself.

### Game overlay

Pick the readings, their order, colors, size and position, with a live preview. Any sensor can be a line of its own.

<img src="assets/readme/game-overlay.png" width="100%" alt="The Game overlay editor: switches for graphics card, processor, power and memory lines next to a preview of the overlay on an example scene">

On Windows, Cinder draws the overlay in its own window and puts nothing inside the game, so a game in exclusive fullscreen
hides it. On Linux, MangoHud draws it, also in Steam's Game Mode.

### Graphics card, processor and fan tuning

Set power limits, clocks, voltage and fan curves. Nothing changes until you click **Apply**, graphics card values stay inside the
range the card reports, and **Stock** loads the original settings again.

<img src="assets/readme/tuning-graphics.png" width="100%" alt="Graphics card tuning on a Radeon RX 7900 XTX: sliders for power limit, core clock, memory clock and voltage offset next to a fan curve editor">

Case fans can follow the processor, the graphics card, or whichever is hotter. They go to full speed if either reaches 90 °C.
On Windows, NVIDIA is the only graphics card they can follow or react to.

<img src="assets/readme/tuning-fans.png" width="100%" alt="Case fan tuning: two fans with their own temperature curves, one following the processor and one the graphics card">

These pictures show Linux. Controls differ by card and system; on Windows, graphics card tuning is beta and case fan control
is experimental. [Tuning in detail](docs/user-guide.md#tuning)

> [!CAUTION]
> Tuning can crash games or freeze the PC. Change one thing at a time, in small steps.

### Stress testing

Load the processor or the graphics card for 1 to 60 minutes and watch temperature, clock, power and score. Cinder says whether
the part is being held back, if your hardware reports it, and stops at a temperature you choose wherever it can read one.

<img src="assets/readme/stress-test.png" width="100%" alt="A processor stress test running, with time left, temperature, clock, power, score and live graphs">

### Health and diagnostics

See a drive's wear, temperature limits and errors before they become a problem. Cinder also covers batteries, error-correcting
memory, and the crashes and errors in your system's logs.

<img src="assets/readme/drive-health.png" width="100%" alt="The health of a Samsung SSD 980 PRO: 1% of its lifetime used, 28.5 TB written, temperature limits and no errors">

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

## Download

**Cinder Beta 0.21.4** · [Release page](https://github.com/Kryzillo/cinder/releases/tag/v0.21.4) ·
[Latest release](https://github.com/Kryzillo/cinder/releases/latest) ·
[All releases](https://github.com/Kryzillo/cinder/releases) ·
[Checksums](https://github.com/Kryzillo/cinder/releases/download/v0.21.4/SHA256SUMS.txt)

If Cinder is already open, quit it first (Ctrl+Q).

### Windows

Windows 10 version 1809 or newer, or Windows 11, 64-bit (x86-64).

- **[Installer](https://github.com/Kryzillo/cinder/releases/download/v0.21.4/Cinder-0.21.4-Setup-x64.exe)** (recommended): run it. It needs no administrator rights.
- **[Portable ZIP](https://github.com/Kryzillo/cinder/releases/download/v0.21.4/Cinder-0.21.4-windows-x64-portable.zip)**: unpack it and open `cinder.exe`.

> [!NOTE]
> Cinder isn't code-signed yet, so Windows may say "Windows protected your PC". Click **More info**, then **Run anyway**.

**Remove it** in Cinder under **Settings → Troubleshooting**, or in Windows under **Settings → Apps**.
[Removing a portable copy](docs/user-guide.md#installing-and-removing)

### Linux

64-bit (x86-64) with glibc 2.34 or newer, such as Ubuntu 22.04, Debian 12, Fedora 35, RHEL 9 or SteamOS 3.5.

- **[Cinder-0.21.4-linux-x86_64.tar.gz](https://github.com/Kryzillo/cinder/releases/download/v0.21.4/Cinder-0.21.4-linux-x86_64.tar.gz)**: unpack it, open `cinder` and click **Install**. Or use a terminal:

```bash
tar -xzf Cinder-0.21.4-linux-x86_64.tar.gz
cd Cinder-0.21.4-linux-x86_64
./install.sh
```

Don't use `sudo`: Cinder installs for your account only. The background service for tuning is optional, and set up inside the app.

**Remove it** in Cinder under **Settings → Troubleshooting**, or with `~/.local/share/cinder/cinder --uninstall`. That also removes the background service.

### Check your download

Put [SHA256SUMS.txt](https://github.com/Kryzillo/cinder/releases/download/v0.21.4/SHA256SUMS.txt) next to the file you downloaded.

On Linux, this should print `OK`:

```bash
sha256sum -c --ignore-missing SHA256SUMS.txt
```

On Windows, compare this with the line in the file:

```powershell
Get-FileHash .\Cinder-0.21.4-Setup-x64.exe
```

The checksums are also [signed with Cinder's own key](docs/release-signing.md#checking-a-download-by-hand). Cinder checks that
signature before it installs an update.

**Pre-releases** are for testing and can have more bugs. Cinder only offers them if you turn on **Download pre-release versions**
in Settings.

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

## Documentation and support

- **Using Cinder**: [User guide](docs/user-guide.md) · [Windows hardware service and PawnIO](docs/windows-driver/install.md)
- **Compatibility**: [Support matrix](SUPPORT_MATRIX.md) · [Testing guide](TESTING.md) · [Windows hardware support](docs/windows-driver/support.md)
- **Changes**: [Releases](https://github.com/Kryzillo/cinder/releases) · [Changelog](CHANGELOG.md) · [Release plan](RELEASE_PLAN.md)
- **Trust**: [Privacy](docs/privacy.md) · [Code signing policy](#code-signing-policy) · [Release signatures](docs/release-signing.md)
- **Development**: [Building and code layout](docs/building.md) · [Windows hardware design](docs/windows-driver/README.md)

**Found a bug?** [Open an issue](https://github.com/Kryzillo/cinder/issues) with what you did, what happened and your hardware.
**Create test report** on the System page collects the details for you.

### Privacy

Cinder needs no account. It makes two connections by itself, and you can turn both off: it asks GitHub for updates, and on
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

## License

MIT. The bundled Geist font is under the SIL Open Font License (`assets/fonts/Geist-LICENSE.txt`). The Windows version
contains three unchanged modules of the PawnIO project, which are under the LGPL 2.1 or later. The licenses of all
fonts, icons, libraries and modules built into Cinder are in [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt),
which is in every download.

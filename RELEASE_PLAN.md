# Release plan

Where Cinder stands for a public release, and what's left. The newest version is Beta 0.21.2 (2026-12-30). 1.0.0 follows
once the hardware checks below are done, all but number 8, which needs 1.0.0 itself. Cinder's updater offers
pre-releases only to those who ask for them in Settings → Updates (since Beta 0.21.2).

Beta 0.21.0 pre-release 1 adds hardware readings on Windows (processor temperature and power, case fan speeds) through
the PawnIO driver and a hardware service of Cinder's own. Only its Intel processor readings have run on real hardware,
on one laptop; see check 13 and [docs/windows-driver](docs/windows-driver/README.md). Beta 0.21.0 itself adds named
motherboard readings, crashes and errors, battery, performance over time and network diagnostics; see check 14.

## Before 1.0.0

### Hardware checks

Pre-release 2 changed how Cinder writes fan speeds, tunes and power limits. Those changes are checked by automatic tests
with made-up files and stand-ins for the drivers; none has run on real hardware yet (SUPPORT_MATRIX.md, "Written but
untested"). All but number 8 should pass first. The order is by how much harm a fault would do; how to do each one is in
TESTING.md.

1. **Case fans go back to the motherboard**, also from 100%, and Cinder takes them over again after a sleep. A fault
   leaves a fan too slow, or stopped, with nobody watching the temperature.
   ([Case fans](TESTING.md#case-fans-linux))
2. **A tune that crashed the PC isn't put back at the next start**: on Linux after a crash and after a driver reset, on
   Windows also after uninstalling and installing again. A fault can crash the PC at every start.
   ([Tuning a graphics card](TESTING.md#tuning-a-graphics-card))
3. **A tune goes to the right card, and only that one**: one Radeon each of the RX 400/500/Vega, RX 5000/6000 and RX
   7000/9000 kind on Linux, one Radeon on Windows, a card swapped for another, and a PC with two cards.
   ([Tuning a graphics card](TESTING.md#tuning-a-graphics-card),
   [PCs with two graphics cards](TESTING.md#pcs-with-two-graphics-cards))
4. **The background service after an update**: from 0.19.2 and from pre-release 1, with an encrypted home folder, on
   Ubuntu 22.04 or a relative, and on a Ryzen laptop or Steam Deck, which must be left alone.
   ([Background service](TESTING.md#background-service-linux))
5. **Processor limits** hold, and stock comes back: Intel and AMD on Linux, one real PC on Windows.
   ([Processor tuning](TESTING.md#processor-tuning))
6. **A stress test stops at its temperature limit**, and ends when the PC slept.
   ([Stress tests](TESTING.md#stress-tests))
7. **Formatting a USB stick** on Linux and on a real Windows PC, with the second password prompt canceled and with an
   attempt to close Cinder in the middle. ([Formatting a drive](TESTING.md#formatting-a-drive))
8. **An update between two versions that both have the updater**, on Linux and on a real Windows PC. From a pre-release
   to Beta 0.20.0 it worked on the Windows and Ubuntu test VMs; a real Windows PC is still to do. Try it again on both
   systems as soon as 1.0.0 is up, before telling anyone about it. ([Updates](TESTING.md#updates))
9. **Uninstalling on Windows with a tuned Radeon**: the card is back at AMD's defaults and the uninstaller finishes.
   ([Tuning a graphics card](TESTING.md#tuning-a-graphics-card))
10. **Health and the drive benchmark on a real Windows PC with an NVMe drive**, beside CrystalDiskInfo and
    CrystalDiskMark. ([Health](TESTING.md#health), [Drive benchmark](TESTING.md#drive-benchmark))
11. **A laptop with two graphics cards**: does the second one stay asleep, and what does Cinder cost on battery?
    ([Laptops](TESTING.md#laptops))
12. **Readings and everyday use**: one NVIDIA card, one Ryzen processor and one Intel graphics chip on Linux and on
    Windows; a real game's session; signing in and out; the window on GNOME.
    ([Try it](TESTING.md#2-try-it), [Game sessions](TESTING.md#game-sessions),
    [Starting and closing](TESTING.md#starting-and-closing))
13. **Hardware readings on Windows** (Beta 0.21.0 pre-release 1): on a real Intel desktop, a real AMD desktop, a board
    with a Nuvoton chip and one with an ITE chip, and a laptop, beside the firmware's hardware monitor page or another
    monitoring program; with Memory Integrity on; across a sleep; set-up, update, removal and uninstalling. Part of it
    has run on one Intel laptop; the rest is checked against simulated hardware only and still to do. A fault in the
    processor readings shows a wrong figure; the motherboard chip is read by writing a few bytes to it, which is why it
    stays experimental and off by default until boards have been tried. ([Hardware
    sensors](TESTING.md#hardware-sensors-windows), [docs/windows-driver/testing.md](docs/windows-driver/testing.md))
14. **Beta 0.21.0's new parts**: the new pages in Cinder's own window on a real PC; a laptop charging and on
    battery; a connected Wi-Fi, a pulled cable and a sleep; a crash of a real PC and what is shown before it; one
    real game over six sessions or more on Windows; voltage names beside the firmware's page on any listed board. None
    of these has been seen yet, except in a Windows virtual machine (the pages, a blue screen, a pulled cable). ([Crashes and errors](TESTING.md#crashes-and-errors), [Performance over
    time](TESTING.md#performance-over-time), [Laptops](TESTING.md#laptops), [Network
    diagnostics](TESTING.md#network-diagnostics), [Motherboard sensors](TESTING.md#motherboard-sensors-and-fan-names))

NVIDIA tuning stays marked beta and off by default until an NVIDIA card has passed its checks, and so does AMD tuning on
Windows. If nobody with such a card turns up, 1.0.0 can ship with them that
way.

### Building and publishing

- Every release needs its notes first: [docs/release-notes](docs/release-notes/README.md) has the format and the steps.
- The setup program, its uninstaller and the packaging script changed in pre-release 2. Builds made by hand were tried on
  the test PCs (SUPPORT_MATRIX.md). The setup program GitHub makes has to be installed, updated over an older version and
  uninstalled once for every release.
- `cargo +1.95 check --locked --all-targets`: Cargo.toml names Rust 1.95 as the oldest version that works, and nobody
  has built with exactly that one yet.
- The license list has to be current (see "Third-party licenses" below); CI stops if it isn't.
- Before publishing a draft release, look at its **pre-release** mark on GitHub: v1.0.0 must not have it, or Cinder
  never offers it to anyone; a `-pre.N` version must have it, or the update check in Beta 0.19.2 fails. CI sets the mark
  from the tag; check it anyway.

### Known limits that ship with 1.0.0

SUPPORT_MATRIX.md has the full list under "Known limits". The ones people are most likely to notice:

- On a laptop, reading the second graphics card can keep it awake, which costs battery.
- Windows: processor temperature and power, and case fan speeds, only with the PawnIO driver (which the user installs)
  and Cinder's hardware service; without them there are none, and a processor stress test can't stop for heat. Until
  check 13 is done they stay marked as not yet run on real hardware, and the motherboard's sensor chip stays
  experimental and off by default. Cinder's part of it is not code-signed, so Windows' permission prompt shows an
  unknown publisher. [docs/windows-driver/limits.md](docs/windows-driver/limits.md) has the limits and the open
  security concerns.
- Downloads aren't signed: Windows shows a warning, and see "Signing" below.
- NVIDIA tuning is in beta. Intel graphics cards, and graphics built into an AMD processor on Linux, can't be tuned.
- Case fans can only be controlled on motherboards with a Nuvoton fan chip. On Windows that is in beta, off by default,
  works only while Cinder is open and has not run on a real board.
- Two graphics cards of the same model can't always be told apart. The graphics stress test then doesn't start (on
  Linux only with two NVIDIA cards).
- Linux: no frame rates in game sessions. Nothing keeps the PC awake during a long test.
- Windows: the game overlay doesn't show over games in exclusive fullscreen.
- Linux PCs with two processors: the overall temperature, power and power limits are the first processor's only.

## Signing

**What is protected today.** Cinder's updater only downloads from GitHub, over an encrypted connection. The file's size
and its SHA-256 checksum have to match what the release says (GitHub's own figure and the release's checksum list), or
the download is thrown away. On Windows the setup program is checked again right before it runs. That catches a damaged
or swapped file.

**What isn't.** The checksums come from the same GitHub account as the files. Someone who takes over that account could
publish a bad file with matching checksums, and Cinder would accept it.

1. **A signing key for the release files.** Only the owner can make it: a key kept off GitHub (minisign or similar), with
   its public half built into Cinder and `src/update.rs` requiring a valid signature. Copies installed before that can't
   check signatures, so the earlier it is in, the better. Without it, 1.0.0 ships with the limit above.
2. **Windows code signing.** Unsigned installers get a SmartScreen warning ("Windows protected your PC") until enough
   people download them. Options: Azure Trusted Signing (about $10 a month, needs an identity check), or SignPath's free
   plan for open-source projects. Sign `cinder.exe` and the setup program in the `windows` CI job. Since Beta 0.21.0
   pre-release 1 this matters more: the hardware service is set up through Windows' permission prompt, which shows an
   unknown publisher for an unsigned `cinder.exe`
   ([docs/windows-driver/signing.md](docs/windows-driver/signing.md)).

## Settled

- **App ID.** It stays `io.github.cinder_app.Cinder`. The public betas already use it for the menu entry, the login item,
  notifications and the taskbar, so another one would leave those behind on people's PCs. Flathub wants an ID that
  matches an account you control; a Flatpak gets its own ID when it is made. The ID is written in `src/settings.rs` and
  `packaging/windows/cinder.iss`, and a test checks that the two match.
- **Third-party licenses.** `THIRD-PARTY-LICENSES.txt` is in every download. `python3 tools/licenses.py` makes it. Run it
  again after any change to `Cargo.lock` or to the features in `Cargo.toml`; CI checks that it is current.

## Linux app stores

- **Flathub** is where Linux "app store" users (GNOME Software, KDE Discover, the SteamOS Discover store) get apps.
  Cinder's monitoring works in a Flatpak with `--filesystem=/sys:ro` style access to hwmon and DRM, but two
  things need work:
  - The background service (tuning, fan control, CPU power) installs a root helper through pkexec. Flatpak
    apps can't do that. Options: offer the service as a separate download, or run setup through
    `flatpak-spawn --host` (Flathub reviewers may refuse this). Simplest first step: ship the Flatpak as a
    monitor only, with tuning shown as "needs the full version".
  - The in-game overlay talks to MangoHud on the host; check it works from the sandbox.
  - Needs: an app ID of its own, an AppStream metainfo file with screenshots, the Flatpak manifest with vendored
    crates (`flatpak-cargo-generator`), and a Flathub submission pull request.
- **AppImage** is an easy extra download for people who want one file; the tarball covers the same need today.

## Windows app stores

- **winget**: submit a manifest pointing at the GitHub release's setup program (per-user install is supported).
- **Microsoft Store**: needs an MSIX package and a developer account (one-time fee). Signing is handled by the
  Store.

## Features that would make Windows match Linux

- **CPU temperature and power.** In since Beta 0.21.0 pre-release 1, through PawnIO (a signed driver the user installs)
  and a hardware service of Cinder's own, as an optional extra like the Linux background service. Run on one
  Intel laptop so far. Left to do: a second processor socket, AMD core voltage, and what
  [docs/windows-driver/limits.md](docs/windows-driver/limits.md) lists under "Recommended next steps".
- **Fan speeds.** In since the same pre-release for 13 Nuvoton and ITE sensor chips, experimental and off by default;
  the chips' voltages since Beta 0.21.0 itself.
- **Fan control.** In since Beta 0.21.2 for 8 Nuvoton chips, in beta and off by default. Left to do: a run on a real
  board, ITE chips, AMD and Intel cards' temperatures, and fans that go on while Cinder is closed.
- **Graphics tuning.** AMD (through ADLX) and NVIDIA (through NVML and a background task) are in, see SUPPORT_MATRIX.md
  for what has run. Intel would go through its IGCL library.
- **In-game overlay over exclusive fullscreen.** Cinder draws its overlay in a window of its own (src/hud.rs). This would
  need a Direct3D/Vulkan hook (like RTSS). Large job.
- **Processor tuning.** Boost and a maximum clock are set through the power plan. With the hardware service an Intel
  processor's power limits, core voltage and what is holding it back are shown, and a processor stress test can stop
  for heat. Setting the power limits on Windows is not started: it needs a way to send requests into the service,
  which on purpose takes only case fan rules.

## Linux extras

- Intel graphics card tuning (power limit, clock offsets, fans) through the xe/i915 driver.
